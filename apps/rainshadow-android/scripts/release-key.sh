#!/bin/bash
# Make the Android release key once and hand it to CI (.github/workflows/android.yml):
#   apps/rainshadow-android/scripts/release-key.sh [keystore path]
# * writes a PKCS12 keystore (default ~/.config/rainshadow/android-release.p12; EC P-256,
#   valid 30 years) with a random password, printed once: keep both somewhere safe (a
#   password manager). Every APK must be signed with this key for updates to install;
#   if it's lost, people have to uninstall (and lose their data) to install a new one.
# * sets the repository secrets ANDROID_KEYSTORE, ANDROID_KEYSTORE_PASSWORD and
#   ANDROID_KEY_ALIAS with `gh` (asks first),
# * writes the certificate's SHA-256 to apps/rainshadow-android/release-cert.sha256:
#   commit it, and CI refuses an APK signed by any other key.
# Refuses to overwrite an existing keystore.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
android="$(cd "$here/.." && pwd)"
ks="${1:-$HOME/.config/rainshadow/android-release.p12}"
alias=rainshadow

[ -e "$ks" ] && { echo "release-key.sh: $ks exists already; not overwriting it" >&2; exit 1; }
mkdir -p "$(dirname "$ks")"
umask 077
pass="$(openssl rand -base64 24 | tr -d '/+=' | cut -c1-28)"
keytool -genkeypair -keystore "$ks" -storetype PKCS12 -storepass "$pass" -alias "$alias" \
  -keyalg EC -groupname secp256r1 -sigalg SHA256withECDSA -validity 10950 \
  -dname "CN=rainshadow, O=rainshadow" >/dev/null 2>&1
cert="$(keytool -list -v -keystore "$ks" -storetype PKCS12 -storepass "$pass" -alias "$alias" \
  | sed -n 's/^[[:space:]]*SHA256: //p' | tr -d ':' | tr 'A-F' 'a-f')"
echo "$cert" > "$android/release-cert.sha256"

echo "keystore:    $ks"
echo "alias:       $alias"
echo "password:    $pass"
echo "certificate: $cert (written to apps/rainshadow-android/release-cert.sha256: commit it)"
echo
echo "Store the keystore and password somewhere safe now."
read -r -p "Set the GitHub repository secrets with gh? [y/N] " yes
if [ "$yes" = y ] || [ "$yes" = Y ]; then
  base64 < "$ks" | tr -d '\n' | gh secret set ANDROID_KEYSTORE
  printf '%s' "$pass" | gh secret set ANDROID_KEYSTORE_PASSWORD
  printf '%s' "$alias" | gh secret set ANDROID_KEY_ALIAS
  echo "Secrets set. The next android workflow run on main publishes a release."
fi
