//! Length checks on HPKE public keys that arrive from other members (SPEC §3, §8.4a).
//!
//! The X-Wing KEM of ciphersuite 0x004D has 1216-byte public keys (32 bytes of X25519 and
//! 1184 of ML-KEM-768). `libcrux-kem 0.0.9`, which `openmls_libcrux_crypto 0.4` pins through
//! `hpke-rs-libcrux 0.7`, panics instead of returning an error when asked to encapsulate to a
//! shorter one (RUSTSEC-2026-0331). OpenMLS verifies the signature over a leaf node or
//! KeyPackage but never checks that its encryption key has the length the ciphersuite
//! demands, so a member could publish a leaf, a KeyPackage or a GroupInfo/Welcome tree whose
//! key makes every later commit by anyone else panic, with the poisoned tree saved on disk.
//!
//! Every place where tree material comes in from outside runs these checks first and treats
//! a failure like any other invalid commit, Welcome, GroupInfo or KeyPackage: rejected and
//! skipped. They stay useful after the libcrux upgrade: a key of the wrong length can never
//! be encrypted to, so the group it is in would be broken for everyone anyway.

use openmls::prelude::tls_codec::Serialize as _;
use openmls::prelude::group_info::VerifiableGroupInfo;
use openmls::prelude::{KeyPackage, Member, Node, ParentNode, RatchetTreeIn};
use openmls::treesync::{EncryptionKey, RatchetTree};

/// Public key length of the X-Wing KEM (draft-connolly-cfrg-xwing-kem-06).
pub(crate) const XWING_PK_LEN: usize = 32 + 1184;

/// Content length of the TLS variable-length byte string at the start of `bytes`
/// (RFC 9420 §2.1.2: QUIC-style 1/2/4-byte length prefixes).
fn vl_len(bytes: &[u8]) -> Option<usize> {
    let b0 = *bytes.first()? as usize;
    Some(match b0 >> 6 {
        0 => b0,
        1 => ((b0 & 0x3f) << 8) | *bytes.get(1)? as usize,
        2 => {
            let rest = bytes.get(1..4)?;
            ((b0 & 0x3f) << 24)
                | (rest[0] as usize) << 16
                | (rest[1] as usize) << 8
                | rest[2] as usize
        }
        _ => return None,
    })
}

/// Does this leaf or parent encryption key have the X-Wing length? OpenMLS exposes the key
/// bytes only through TLS serialization (a variable-length byte string).
pub(crate) fn encryption_key_ok(k: &EncryptionKey) -> bool {
    k.tls_serialize_detached()
        .ok()
        .and_then(|b| vl_len(&b))
        .is_some_and(|n| n == XWING_PK_LEN)
}

/// A parent node serializes as `encryption_key<V> parent_hash<V> unmerged_leaves<V>`; OpenMLS
/// has no public accessor for its key.
fn parent_ok(p: &ParentNode) -> bool {
    p.tls_serialize_detached()
        .ok()
        .and_then(|b| vl_len(&b))
        .is_some_and(|n| n == XWING_PK_LEN)
}

/// Is every encryption key in this tree node the right length?
pub(crate) fn node_ok(n: &Node) -> bool {
    match n {
        Node::LeafNode(l) => encryption_key_ok(l.encryption_key()),
        Node::ParentNode(p) => parent_ok(p),
    }
}

/// Every encryption key of every node in `tree` has the X-Wing length.
pub(crate) fn tree_ok(tree: &RatchetTree) -> bool {
    tree.nodes().all(node_ok)
}

/// The same for a tree that hasn't been verified yet: the one in a GroupInfo fetched from a
/// join slot, checked *before* the external commit encrypts its path to these keys.
pub(crate) fn tree_in_ok(tree: &RatchetTreeIn) -> bool {
    // `NodeIn` isn't nameable outside OpenMLS. Either kind serializes as a one-byte node
    // type followed by the node, whose first field is `encryption_key<V>`.
    tree.nodes().all(|n| {
        n.tls_serialize_detached()
            .ok()
            .and_then(|b| vl_len(b.get(1..)?))
            .is_some_and(|len| len == XWING_PK_LEN)
    })
}

/// Every leaf of a group offered by a Welcome (before it is joined) has a key of the right
/// length. Parent nodes are checked with [`tree_ok`] once the group exists.
pub(crate) fn members_ok(members: impl Iterator<Item = Member>) -> bool {
    members
        .into_iter()
        .all(|m| m.encryption_key.len() == XWING_PK_LEN)
}

/// A KeyPackage's init key (the Welcome is encrypted to it) and its leaf's encryption key.
pub(crate) fn key_package_ok(kp: &KeyPackage) -> bool {
    kp.hpke_init_key().as_slice().len() == XWING_PK_LEN
        && encryption_key_ok(kp.leaf_node().encryption_key())
}

/// A GroupInfo fetched from a join slot, before an external commit is built from it. The
/// commit encrypts its path to the tree ([`tree_in_ok`]) and its init secret to the
/// `external_pub` extension, so both must carry X-Wing keys; a GroupInfo without an
/// `external_pub` can't be joined externally at all.
pub(crate) fn group_info_ok(gi: &VerifiableGroupInfo) -> bool {
    let ext = gi.extensions();
    ext.external_pub()
        .is_some_and(|e| e.external_pub().as_slice().len() == XWING_PK_LEN)
        && ext
            .ratchet_tree()
            .is_some_and(|e| tree_in_ok(e.ratchet_tree()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openmls::prelude::tls_codec::Deserialize as _;

    #[test]
    fn vl_len_decodes_every_prefix_width() {
        assert_eq!(vl_len(&[0]), Some(0));
        assert_eq!(vl_len(&[0x3f]), Some(63));
        assert_eq!(vl_len(&[0x40, 0x40]), Some(64));
        assert_eq!(vl_len(&[0x44, 0xc0]), Some(1216));
        assert_eq!(vl_len(&[0x7f, 0xff]), Some(16383));
        assert_eq!(vl_len(&[0x80, 0x00, 0x40, 0x00]), Some(16384));
        assert_eq!(vl_len(&[0xc0]), None, "reserved prefix");
        assert_eq!(vl_len(&[]), None);
        assert_eq!(vl_len(&[0x44]), None, "truncated prefix");
    }

    fn key_of(len: usize) -> EncryptionKey {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&match len {
            n if n < 64 => vec![n as u8],
            n => vec![0x40 | (n >> 8) as u8, n as u8],
        });
        bytes.extend(std::iter::repeat_n(7u8, len));
        EncryptionKey::tls_deserialize_exact(&bytes).unwrap()
    }

    #[test]
    fn only_xwing_length_keys_pass() {
        assert!(encryption_key_ok(&key_of(XWING_PK_LEN)));
        for bad in [0usize, 10, 32, 1184, XWING_PK_LEN - 1, XWING_PK_LEN + 1] {
            assert!(!encryption_key_ok(&key_of(bad)), "{bad}");
        }
    }

    /// The guard never rejects honest material: a real three-member X-Wing group's tree
    /// (leaves and the parent nodes a path commit filled), its members, its tree as a
    /// joiner would receive it, and real KeyPackages all pass.
    #[test]
    fn honest_group_passes_every_check() {
        use openmls::prelude::tls_codec::Serialize as _;
        use openmls::prelude::{
            BasicCredential, CredentialWithKey, MlsGroup, MlsGroupCreateConfig,
        };
        use openmls_basic_credential::SignatureKeyPair;
        use openmls_traits::OpenMlsProvider as _;
        use openmls_traits::types::SignatureScheme;

        let p = crate::provider::RProvider::new().unwrap();
        let cs = crate::engine::CS;
        let ident = |id: &[u8]| {
            let s = SignatureKeyPair::new(SignatureScheme::ED25519).unwrap();
            s.store(p.storage()).unwrap();
            let c = CredentialWithKey {
                credential: BasicCredential::new(id.to_vec()).into(),
                signature_key: s.public().into(),
            };
            (s, c)
        };
        let (sa, ca) = ident(b"alice");
        let cfg = MlsGroupCreateConfig::builder()
            .ciphersuite(cs)
            .use_ratchet_tree_extension(true)
            .build();
        let mut g = MlsGroup::new(&p, &sa, &cfg, ca).unwrap();
        assert!(tree_ok(&g.export_ratchet_tree()), "one leaf");
        let kps: Vec<KeyPackage> = [&b"bob"[..], b"carol"]
            .into_iter()
            .map(|id| {
                let (s, c) = ident(id);
                let kp = KeyPackage::builder()
                    .build(cs, &p, &s, c)
                    .unwrap()
                    .key_package()
                    .clone();
                assert!(key_package_ok(&kp), "{id:?}'s KeyPackage");
                kp
            })
            .collect();
        g.add_members(&p, &sa, &kps).unwrap();
        g.merge_pending_commit(&p).unwrap();
        // A second commit with a path fills the parent nodes too.
        g.self_update(&p, &sa, Default::default()).unwrap();
        g.merge_pending_commit(&p).unwrap();
        let tree = g.export_ratchet_tree();
        assert!(
            tree.nodes().any(|n| matches!(n, Node::ParentNode(_))),
            "has parents"
        );
        assert!(tree_ok(&tree));
        assert_eq!(g.members().count(), 3);
        assert!(members_ok(g.members()));
        let tree_in =
            RatchetTreeIn::tls_deserialize_exact(tree.tls_serialize_detached().unwrap()).unwrap();
        assert!(tree_in_ok(&tree_in));
    }
}
