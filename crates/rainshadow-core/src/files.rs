//! Shared files (SPEC §8.8): the engine side. The chunk transfers themselves run in
//! [`crate::api::Client`] *without* the engine lock (a 64 MB upload must not stall polling);
//! the engine only picks the transport, posts the `File` message and keeps the local cache.
//!
//! Cache: every file I send or open is kept at `files/<hex>.bin` in the data dir, a private
//! file like history (encrypted at rest when the dir is, SPEC §9.1), so it outlives the
//! server's TTL. `<hex>` is derived from the file secret, so it names nothing.

use super::*;
use rainshadow_proto::app::FileShare;
use rainshadow_proto::files as pf;

/// Concurrent chunk transfers per file.
pub(crate) const FILE_PARALLELISM: usize = 4;

pub(crate) fn cache_rel(secret: &Secret32) -> String {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    h.update(b"rainshadow/v1/file-cache\0");
    h.update(secret.as_bytes());
    let d: [u8; 32] = h.finalize().into();
    format!("files/{}.bin", crate::store::hex(&d[..16]))
}

/// What a transfer needs, taken under the lock and used without it.
pub(crate) struct FileTarget {
    pub url: String,
    /// The buffer's network scope (SPEC §6.3): chunks are slots of that network, written with
    /// its current write key, read by their scoped ID.
    pub link: crate::transport::Link,
    pub ttl_secs: u64,
}

impl Engine {
    /// Transport for files shared in `buffer`; fails for buffers that aren't a group I'm in.
    pub(crate) fn file_target(&mut self, buffer: &BufferId) -> Result<FileTarget> {
        let g = GroupRef::from_buffer(buffer)?;
        self.grec(&g)?;
        let url = self.net(g.net())?.server_url.clone();
        self.require_online(&url, "sending a file")?;
        let link = self.transport_for_net(g.net())?;
        let ttl_secs = self
            .servers()
            .iter()
            .find(|s| s.url == url)
            .map(|s| s.ttl_secs)
            .unwrap_or(0);
        Ok(FileTarget { url, link, ttl_secs })
    }

    /// The file attached to line `id` in `buffer`.
    pub(crate) fn file_share(&mut self, buffer: &BufferId, id: MsgId) -> Result<FileShare> {
        self.ensure_hist(buffer);
        self.hist[buffer]
            .lines
            .iter()
            .find(|l| l.id == Some(id) && !l.state.is_discarded())
            .ok_or_else(|| ClientError::NoSuchMsgId(id.to_hex()[..6].to_string()))?
            .file
            .clone()
            .ok_or_else(|| ClientError::Invalid("that message has no file".into()))
    }

    pub(crate) fn file_is_cached(&self, f: &FileShare) -> bool {
        self.paths.dir.join(cache_rel(&f.secret)).is_file()
    }

    /// The cached bytes of a file, if I have them (and they still match).
    pub(crate) fn read_cached_file(&self, f: &FileShare) -> Option<Vec<u8>> {
        let b = self.paths.read(&cache_rel(&f.secret)).ok()??;
        (b.len() as u64 == f.size && pf::sha256(&b) == f.sha256).then(|| b.to_vec())
    }

    /// Keep a file locally; then re-render every line showing it (`cached` changed).
    pub(crate) fn cache_file(&mut self, buffer: &BufferId, id: MsgId, f: &FileShare, bytes: &[u8]) {
        if let Err(e) = self.paths.write(&cache_rel(&f.secret), bytes) {
            self.emit(Event::Error {
                buffer: Some(buffer.clone()),
                text: format!("couldn't keep {} locally: {e}", f.name),
            });
            return;
        }
        if let Some(cl) = self.render_id(buffer, &id) {
            self.emit(Event::LineUpdated(cl));
        }
    }

    /// Post the `File` message for chunks already uploaded, echo it and cache the bytes.
    pub(crate) async fn post_file(
        &mut self,
        buffer: &BufferId,
        share: FileShare,
        bytes: &[u8],
    ) -> Result<MsgId> {
        let g = GroupRef::from_buffer(buffer)?;
        let body = AppBody::File(share.clone());
        let (id, msg, queued) = self.post_app(&g, body.clone()).await?;
        let me = self.my_member(g.net())?;
        if queued {
            self.queue_mark.insert(id);
        }
        // Cache before the echo, so the first render already says `cached`.
        let _ = self.paths.write(&cache_rel(&share.secret), bytes);
        self.apply_body(&g, me, id, msg.ts_ms, body, true);
        self.queue_mark.remove(&id);
        Ok(id)
    }

    /// Received (or echoed) `File`: a line whose text is the caption.
    pub(crate) fn apply_file(&mut self, g: &GroupRef, sender: MemberId, id: MsgId, ts_ms: u64, f: FileShare, mine: bool) {
        if !f.is_valid() {
            return;
        }
        let state = if mine && self.queue_mark.remove(&id) {
            StoredState::Pending
        } else {
            StoredState::Sent
        };
        self.push_line(
            &g.buffer(),
            StoredLine {
                id: Some(id),
                from: Some(sender),
                nick: short_hex(&sender),
                ts_ms,
                kind: Kind::Privmsg,
                text: f.caption.clone(),
                reply_to: f.reply_to,
                edited: false,
                reactions: vec![],
                mine,
                state,
                file: Some(f),
                change: None,
                sent_ms: None,
            },
        );
    }
}

/// macOS: tag a saved file as downloaded (`com.apple.quarantine`), so Gatekeeper checks it
/// before it runs, as it would a browser download. Best effort; elsewhere a no-op.
pub(crate) async fn mark_downloaded(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = tokio::process::Command::new("/usr/bin/xattr")
            .arg("-w")
            .arg("com.apple.quarantine")
            .arg(format!("0081;{secs:08x};rainshadow;"))
            .arg(path)
            .status()
            .await;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

/// A name for `name` in `dir` that doesn't exist yet: `a.pdf`, `a (1).pdf`, ...
pub(crate) fn unique_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap()
}
