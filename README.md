# rainshadow

rainshadow is an end-to-end encrypted chat system that keeps as little as possible visible to
the server. It uses IRC-style concepts: networks, `#channels`, direct messages, nicks, and ops.

- Messages are encrypted with [MLS](https://www.rfc-editor.org/rfc/rfc9420) using a
  post-quantum hybrid ciphersuite (X25519 with ML-KEM-768).
- The server is a dead drop with no accounts. It never sees names, member lists, or which
  messages belong together.
- Clients are available for the terminal, macOS, iOS, and Android.
- You can host your own server, or use one someone else runs.

**Status:** prototype. rainshadow hasn't had an external security audit.

## Install

| Client | How to get it |
|---|---|
| macOS app | Download the `.dmg` from [Download the apps](https://github.com/vfilby/rainshadow/wiki#download-the-apps). |
| Android app | Download the `.apk` from [Download the apps](https://github.com/vfilby/rainshadow/wiki#download-the-apps), or scan its QR code there. |
| Terminal client and server | `brew tap vfilby/rainshadow https://github.com/vfilby/rainshadow.git && brew install rainshadow` |
| Server (Docker) | `ghcr.io/vfilby/rainshadow-server`. See [Run a server](https://github.com/vfilby/rainshadow/wiki/Run-a-server). |
| iOS app | Build from source. See [Build from source](https://github.com/vfilby/rainshadow/wiki/Build-from-source). |

To get started, see [Getting started](https://github.com/vfilby/rainshadow/wiki/Getting-started).

## Documentation

The documentation is in the [wiki](https://github.com/vfilby/rainshadow/wiki).

- [User manual](https://github.com/vfilby/rainshadow/wiki#use-rainshadow)
- [Command reference](https://github.com/vfilby/rainshadow/wiki/Command-reference)
- [Run a server](https://github.com/vfilby/rainshadow/wiki/Run-a-server)
- [Security deep dive](https://github.com/vfilby/rainshadow/wiki/Security-deep-dive)
- [Cryptography](https://github.com/vfilby/rainshadow/wiki/Cryptography)
- [Post-quantum](https://github.com/vfilby/rainshadow/wiki/Post-quantum)
- [Build from source](https://github.com/vfilby/rainshadow/wiki/Build-from-source)
- [Protocol specification](SPEC.md)
- [Changelog](CHANGELOG.md)

## License

rainshadow is licensed under the [GNU Affero General Public License v3.0 or later](LICENSE).
