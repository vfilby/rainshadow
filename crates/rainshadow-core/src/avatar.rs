//! Avatars (SPEC §8.14): a member's picture beside their nick. A child module of `engine`.
//!
//! One picture per account: [`Engine::set_avatar`] keeps it in `State::my_avatar` and says
//! it in every network group I'm in (and in networks I join later). It travels inline in
//! `AppBody::Avatar`, so newcomers can't read one said before their Welcome: each member
//! says theirs again on the next pass after someone joins or links a device, as bots do
//! with their mark (§8.13). The newest `set_ms` per member wins, so a device that is behind
//! never brings an older picture back.
//!
//! Pictures are kept as private files `files/avatar-<id>.bin` (encrypted at rest with the
//! rest of the data dir), where `<id>` is derived from the bytes: UIs cache by it, and two
//! members with the same picture share one file. Received pictures are never decoded here;
//! only [`normalize`] decodes, and only a picture I chose myself.

use super::*;
use crate::store::AvatarRec;
use rainshadow_proto::avatar::{self as pa, Avatar};

/// The private file a picture is kept in, and its ID (32 hex characters).
pub(crate) fn avatar_id(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    h.update(b"rainshadow/v1/avatar\0");
    h.update(bytes);
    let d: [u8; 32] = h.finalize().into();
    crate::store::hex(&d[..16])
}

fn avatar_rel(id: &str) -> String {
    format!("files/avatar-{id}.bin")
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Turn a picture someone picked (PNG, JPEG, GIF or WebP, at most 8192 px on a side) into
/// what goes on the wire: the centre square, shrunk to [`pa::AVATAR_SIDE`] px, as PNG if it
/// is see-through and that fits in [`pa::MAX_AVATAR_BYTES`], else as JPEG on white. The
/// same input always gives the same bytes.
pub fn normalize(bytes: &[u8]) -> Result<Vec<u8>> {
    use image::{DynamicImage, ImageDecoder as _, imageops::FilterType};
    let bad = |what: &str| ClientError::Invalid(format!("can't use that picture: {what}"));
    if rainshadow_proto::files::sniff_image(bytes).is_none() {
        return Err(bad("it isn't a PNG, JPEG, GIF or WebP of at most 8192 px on a side"));
    }
    let mut dec = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| bad(&e.to_string()))?
        .into_decoder()
        .map_err(|e| bad(&e.to_string()))?;
    let orientation = dec.orientation().ok();
    let mut img = DynamicImage::from_decoder(dec).map_err(|e| bad(&e.to_string()))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    let (w, h) = (img.width(), img.height());
    let s = w.min(h);
    let img = img.crop_imm((w - s) / 2, (h - s) / 2, s, s);
    let shrink = |img: &DynamicImage, side: u32| {
        if img.width() > side { img.resize_exact(side, side, FilterType::Lanczos3) } else { img.clone() }
    };
    let img = shrink(&img, pa::AVATAR_SIDE);
    let rgba = img.to_rgba8();
    if rgba.pixels().any(|p| p.0[3] < 255) {
        let mut out = Vec::new();
        let enc = image::codecs::png::PngEncoder::new_with_quality(
            &mut out,
            image::codecs::png::CompressionType::Best,
            image::codecs::png::FilterType::Adaptive,
        );
        if img.write_with_encoder(enc).is_ok() && pa::check(&out).is_some() {
            return Ok(out);
        }
    }
    // Flatten onto white, then trade quality and size until it fits.
    let mut flat = image::RgbImage::new(rgba.width(), rgba.height());
    for (d, p) in flat.pixels_mut().zip(rgba.pixels()) {
        let [r, g, b, a] = p.0;
        let mix = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        *d = image::Rgb([mix(r), mix(g), mix(b)]);
    }
    let flat = DynamicImage::ImageRgb8(flat);
    for side in [pa::AVATAR_SIDE, 192, 128, 96] {
        let img = shrink(&flat, side);
        for q in [85, 75, 60, 45] {
            let mut out = Vec::new();
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q);
            img.write_with_encoder(enc).map_err(|e| bad(&e.to_string()))?;
            if pa::check(&out).is_some() {
                return Ok(out);
            }
        }
    }
    Err(bad("it doesn't shrink small enough"))
}

impl Engine {
    /// `Client::set_avatar`: my picture (already [`normalize`]d), or none, on every network
    /// I'm in. Shown here at once; said on each network now if its server is reachable, else
    /// on a later pass.
    pub async fn set_avatar(&mut self, image: Option<Vec<u8>>) -> Result<()> {
        if let Some(b) = &image
            && pa::check(b).is_none()
        {
            return Err(ClientError::Invalid("that picture isn't a valid avatar".into()));
        }
        let id = image.as_deref().map(avatar_id);
        // The same picture again (a bot restarting with its `--avatar`): nothing to say.
        if self.state.my_avatar.as_ref().map_or(id.is_none(), |a| a.id == id) {
            return Ok(());
        }
        if let (Some(b), Some(id)) = (&image, &id) {
            self.paths.write(&avatar_rel(id), b)?;
        }
        // Strictly newer than the last one, whatever the clock did.
        let prev = self.state.my_avatar.as_ref().map_or(0, |a| a.set_ms);
        let rec = AvatarRec { id, set_ms: now_ms().max(prev + 1) };
        self.state.my_avatar = Some(rec.clone());
        let nets: Vec<NetworkId> = self.state.networks.iter().map(|n| n.id.into()).collect();
        for net in &nets {
            if let Ok(me) = self.my_member(*net) {
                self.store_avatar(*net, me, rec.clone());
            }
            if let Ok(n) = self.net_mut(*net) {
                n.avatar_announced = false;
            }
        }
        self.dirty = true;
        for net in nets {
            // A server that's down now gets it on a later pass (the flag stays clear).
            if let Err(e) = self.announce_avatar(net).await {
                tracing::debug!("avatar not said on a network yet: {e}");
            }
        }
        Ok(())
    }

    /// The ID of my picture, if I set one.
    pub fn my_avatar(&self) -> Option<String> {
        self.state.my_avatar.as_ref().and_then(|a| a.id.clone())
    }

    /// A picture's bytes by its ID (from `Member::avatar`), if I have it.
    pub fn avatar_image(&self, id: &str) -> Result<Vec<u8>> {
        let missing = || ClientError::Invalid("no such avatar".into());
        if !valid_id(id) {
            return Err(missing());
        }
        let b = self.paths.read(&avatar_rel(id))?.ok_or_else(missing)?;
        (avatar_id(&b) == id).then(|| b.to_vec()).ok_or_else(missing)
    }

    /// A member's picture ID on a network.
    pub(crate) fn avatar_of(&self, net: NetworkId, m: &MemberId) -> Option<String> {
        let n = self.net(net).ok()?;
        n.avatars.iter().find(|(x, _)| x == m).and_then(|(_, a)| a.id.clone())
    }

    /// Say my picture on `net` unless I already did since the last newcomer. Never on a
    /// timer: only when it changed, at bootstrap, and after someone joins or links a device.
    pub(crate) async fn announce_avatar(&mut self, net: NetworkId) -> Result<()> {
        let Some(mine) = self.state.my_avatar.clone() else { return Ok(()) };
        let n = self.net(net)?;
        if n.avatar_announced || n.network_secret.is_none() || !n.bootstrapped {
            return Ok(());
        }
        let me = n.my_member;
        // A clear is said too (a few bytes): someone here may still show the old picture.
        let image = match &mine.id {
            None => Some(None),
            Some(id) => match self.paths.read(&avatar_rel(id))? {
                Some(b) => Some(Some(b.to_vec())),
                None => {
                    tracing::warn!("my avatar's file is gone; not saying it");
                    None
                }
            },
        };
        if let Some(image) = image {
            let body = AppBody::Avatar(Avatar { image, set_ms: mine.set_ms });
            self.send_app(&GroupRef::Network(net), body).await?;
            self.store_avatar(net, me, mine);
        }
        self.net_mut(net)?.avatar_announced = true;
        self.dirty = true;
        Ok(())
    }

    /// A network group's `Avatar` from `sender` (SPEC §8.14).
    pub(crate) fn apply_avatar(&mut self, net: NetworkId, sender: MemberId, a: Avatar) {
        if let Some(b) = &a.image
            && pa::check(b).is_none()
        {
            return;
        }
        let Ok(n) = self.net(net) else { return };
        let me = n.my_member;
        if n.avatars.iter().any(|(m, r)| *m == sender && r.set_ms >= a.set_ms) {
            return; // older than, or the same as, what I have
        }
        let id = match &a.image {
            Some(b) => {
                let id = avatar_id(b);
                if let Err(e) = self.paths.write(&avatar_rel(&id), b) {
                    tracing::warn!("couldn't keep an avatar: {e}");
                    return;
                }
                Some(id)
            }
            None => None,
        };
        let rec = AvatarRec { id, set_ms: a.set_ms };
        self.store_avatar(net, sender, rec.clone());
        // Set on another device of mine: it is mine everywhere. Networks where I'm shown with
        // an older one get this one on the next pass.
        if sender == me && self.state.my_avatar.as_ref().is_none_or(|m| m.set_ms < rec.set_ms) {
            self.state.my_avatar = Some(rec.clone());
            for n in self.state.networks.iter_mut() {
                let mine = n.my_member;
                if n.avatars.iter().find(|(m, _)| *m == mine).is_none_or(|(_, r)| *r != rec) {
                    n.avatar_announced = false;
                }
            }
        }
    }

    /// Record `m`'s picture on `net`, drop a file nothing shows any more, and tell the UIs.
    fn store_avatar(&mut self, net: NetworkId, m: MemberId, rec: AvatarRec) {
        let Ok(n) = self.net_mut(net) else { return };
        let old = n.avatars.iter().find(|(x, _)| *x == m).and_then(|(_, r)| r.id.clone());
        n.avatars.retain(|(x, _)| *x != m);
        n.avatars.push((m, rec));
        self.dirty = true;
        if let Some(old) = old {
            self.forget_avatar_file(&old);
        }
        self.members_changed_all(net);
    }

    /// Delete a picture's file unless a member on some network or my own setting still
    /// shows it.
    pub(crate) fn forget_avatar_file(&mut self, id: &str) {
        let used = self.state.my_avatar.as_ref().is_some_and(|a| a.id.as_deref() == Some(id))
            || self
                .state
                .networks
                .iter()
                .any(|n| n.avatars.iter().any(|(_, a)| a.id.as_deref() == Some(id)));
        if !used {
            let _ = std::fs::remove_file(self.paths.dir.join(avatar_rel(id)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(img: image::DynamicImage, fmt: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, fmt).unwrap();
        out.into_inner()
    }

    /// Noise, so the encoders can't make it small for free.
    fn photo(w: u32, h: u32) -> image::DynamicImage {
        let mut x: u32 = 1;
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |_, _| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            image::Rgb([x as u8, (x >> 8) as u8, (x >> 16) as u8])
        }))
    }

    #[test]
    fn a_big_photo_becomes_a_small_square_jpeg() {
        let src = encode(photo(1200, 800), image::ImageFormat::Png);
        let out = normalize(&src).unwrap();
        assert_eq!(pa::check(&out), Some("image/jpeg"));
        let (w, h) = rainshadow_proto::files::image_dimensions(&out).unwrap();
        assert_eq!(w, h);
        assert!(w <= pa::AVATAR_SIDE);
        assert_eq!(normalize(&src).unwrap(), out, "deterministic");
    }

    #[test]
    fn a_see_through_logo_stays_png() {
        let logo = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(300, 300, |x, y| {
            if (x as i32 - 150).pow(2) + (y as i32 - 150).pow(2) < 100 * 100 {
                image::Rgba([10, 20, 30, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        }));
        let out = normalize(&encode(logo, image::ImageFormat::Png)).unwrap();
        assert_eq!(pa::check(&out), Some("image/png"));
        assert_eq!(rainshadow_proto::files::image_dimensions(&out), Some((256, 256)));
    }

    #[test]
    fn small_pictures_are_not_blown_up_and_junk_is_refused() {
        let out = normalize(&encode(photo(40, 60), image::ImageFormat::Jpeg)).unwrap();
        assert_eq!(rainshadow_proto::files::image_dimensions(&out), Some((40, 40)));
        assert!(normalize(b"not a picture").is_err());
        assert!(normalize(b"<svg/>").is_err());
    }

    #[test]
    fn ids_are_hex_of_the_bytes() {
        let id = avatar_id(b"abc");
        assert!(valid_id(&id));
        assert_ne!(id, avatar_id(b"abd"));
        assert!(!valid_id("../../state.json"));
    }
}
