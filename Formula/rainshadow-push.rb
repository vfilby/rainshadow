# Homebrew formula for rainshadow-push, the push relay (SPEC.md §8.9). This repo is its own tap:
#   brew tap vfilby/rainshadow https://git.l.filby.co/vfilby/rainshadow.git
#   brew install vfilby/rainshadow/rainshadow-push
#   brew services start rainshadow-push
# It builds from the tap's clone with Homebrew's Rust. The version is the workspace version in Cargo.toml:
# `brew update && brew upgrade` rebuilds when that is bumped; `brew update && brew reinstall rainshadow-push`
# picks up main in between. (The version must not come from running git: Homebrew evaluates it again inside
# its build sandbox, where git fails, and a different answer there sends the install to another prefix.)
class RainshadowPush < Formula
  TAP_ROOT = Pathname(__dir__).parent

  desc "Push relay for rainshadow: opens wake capabilities and sends content-free APNs pushes"
  homepage "https://git.l.filby.co/vfilby/rainshadow"
  url "file://#{__dir__}/rainshadow.stub", using: :nounzip
  sha256 "0dd19f48816fce1f955d989b109b5266d5e01c37f7739a72879a02654392627b"
  version File.read(TAP_ROOT/"Cargo.toml")[/^version = "([^"]+)"/, 1]
  license "AGPL-3.0-or-later"

  depends_on "rust" => :build

  def install
    # Build out of the tap clone without writing into it.
    ENV["CARGO_TARGET_DIR"] = (buildpath/"target").to_s
    system "cargo", "install", "--locked", "--root", prefix, "--path", (TAP_ROOT/"crates/rainshadow-push").to_s
    (pkgshare/"config.toml.example").write config_example
  end

  def post_install
    (var/"rainshadow-push").mkpath
    (etc/"rainshadow-push").mkpath
    config = etc/"rainshadow-push/config.toml"
    config.write config_example unless config.exist?
    keys = var/"rainshadow-push/relay-keys.json"
    system bin/"rainshadow-push", "--keys", keys, "key", "new" unless keys.exist?
  end

  def config_example
    <<~EOS
      # rainshadow-push settings. Flags and RAINSHADOW_PUSH_* environment variables override these.
      listen = "127.0.0.1:7979"
      keys = "#{var}/rainshadow-push/relay-keys.json"

      # APNs (Apple developer portal → Keys). Without apns_key, pushes are logged, not sent.
      # apns_key = "#{etc}/rainshadow-push/AuthKey_XXXXXXXXXX.p8"
      # apns_key_id = "XXXXXXXXXX"
      # apns_team_id = "XXXXXXXXXX"
      # apns_topic = "com.eff3.rainshadow.ios"
    EOS
  end

  service do
    run [opt_bin/"rainshadow-push", "--config", etc/"rainshadow-push/config.toml"]
    keep_alive true
    working_dir var/"rainshadow-push"
    log_path var/"log/rainshadow-push.log"
    error_log_path var/"log/rainshadow-push.log"
  end

  def caveats
    <<~EOS
      Settings: #{etc}/rainshadow-push/config.toml (APNs key, team, topic).
      Relay keys: #{var}/rainshadow-push/relay-keys.json (secret; the app pins the public half):
        rainshadow-push --config #{etc}/rainshadow-push/config.toml key list
      Run it:  brew services start rainshadow-push
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/rainshadow-push --version")
    system bin/"rainshadow-push", "--keys", testpath/"k.json", "key", "new"
    assert_match(/^0\t/, shell_output("#{bin}/rainshadow-push --keys #{testpath}/k.json key list"))
  end
end
