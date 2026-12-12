# Homebrew formula for rainshadow-push, the push relay for notifications (SPEC.md §8.9). This
# repository is its own tap:
#
#   brew tap vfilby/rainshadow https://github.com/vfilby/rainshadow.git
#   brew install --HEAD rainshadow-push      # until the first release that contains it
#
# scripts/bump.sh adds (and then moves) `url … tag: … revision:` at each minor or major bump, like
# rainshadow.rb's; after that a plain `brew install rainshadow-push` builds the release.
class RainshadowPush < Formula
  desc "Push relay for rainshadow: opens wake capabilities and sends content-free APNs pushes"
  homepage "https://github.com/vfilby/rainshadow"
  license "AGPL-3.0-or-later"
  head "https://github.com/vfilby/rainshadow.git", branch: "main"

  depends_on "cmake" => :build
  depends_on "rust" => :build

  def install
    # Homebrew's Rust, not the toolchain pinned for development.
    rm "rust-toolchain.toml"
    # Homebrew's checkout has no full history to count commits in: stamp the version
    # from the formula (crates/rainshadow-version).
    unless build.head?
      ENV["RAINSHADOW_VERSION"] = version.to_s
      ENV["RAINSHADOW_GIT_HASH"] = stable.specs[:revision].to_s[0, 9]
    end
    system "cargo", "install", *std_cargo_args(path: "crates/rainshadow-push")
  end

  def post_install
    (var/"rainshadow-push").mkpath
    (etc/"rainshadow-push").mkpath
    config = etc/"rainshadow-push/config.toml"
    unless config.exist?
      config.write <<~EOS
        # rainshadow-push settings (wiki: Run a push relay). Flags and RAINSHADOW_PUSH_* environment
        # variables override these.
        listen = "127.0.0.1:7979"
        keys = "#{var}/rainshadow-push/relay-keys.json"

        # APNs (Apple developer portal, Keys). Without apns_key, pushes are logged, not sent.
        # apns_key = "#{etc}/rainshadow-push/AuthKey_XXXXXXXXXX.p8"
        # apns_key_id = "XXXXXXXXXX"
        # apns_team_id = "XXXXXXXXXX"
        # apns_topic = "com.eff3.rainshadow.ios"
      EOS
    end
    keys = var/"rainshadow-push/relay-keys.json"
    system bin/"rainshadow-push", "--keys", keys, "key", "new" unless keys.exist?
  end

  def caveats
    <<~EOS
      Settings: #{etc}/rainshadow-push/config.toml (APNs key, team, topic).
      The relay's key (secret; the app is built with its public half):
        rainshadow-push --config #{etc}/rainshadow-push/config.toml key list
      It listens on 127.0.0.1:7979 and needs public HTTPS in front of it: phones reach it from
      anywhere. For anything long-running, the container image is the supported way
      (docker/README.md, "Push relay").
    EOS
  end

  service do
    run [opt_bin/"rainshadow-push", "--config", etc/"rainshadow-push/config.toml"]
    keep_alive true
    working_dir var/"rainshadow-push"
    log_path var/"log/rainshadow-push.log"
    error_log_path var/"log/rainshadow-push.log"
  end

  test do
    assert_match "rainshadow-push", shell_output("#{bin}/rainshadow-push --version")
    keys = testpath/"k.json"
    system bin/"rainshadow-push", "--keys", keys, "key", "new"
    assert_match(/^0\t/, shell_output("#{bin}/rainshadow-push --keys #{keys} key list"))
    port = free_port
    pid = spawn bin/"rainshadow-push", "--keys", keys, "--listen", "127.0.0.1:#{port}"
    begin
      sleep 2
      system bin/"rainshadow-push", "--listen", "127.0.0.1:#{port}", "health"
    ensure
      Process.kill("TERM", pid)
      Process.wait(pid)
    end
  end
end
