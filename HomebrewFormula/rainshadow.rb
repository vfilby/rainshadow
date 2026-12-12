# Homebrew formula for the rainshadow terminal client and relay server. This repository is
# its own tap:
#
#   brew tap vfilby/rainshadow https://github.com/vfilby/rainshadow.git
#   brew install rainshadow
#
# scripts/bump.sh moves `tag:` and `revision:` at each minor or major bump.
class Rainshadow < Formula
  desc "End-to-end encrypted, metadata-minimizing chat: terminal client and relay server"
  homepage "https://github.com/vfilby/rainshadow"
  url "https://github.com/vfilby/rainshadow.git",
      tag:      "v0.1.0",
      revision: "25712281854d4c209f90e10ef5a531fbd41d28f5"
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
    system "cargo", "install", *std_cargo_args(path: "crates/rainshadow-tui")
    system "cargo", "install", *std_cargo_args(path: "crates/rainshadow-server")
  end

  def post_install
    (var/"rainshadow").mkpath
  end

  def caveats
    <<~EOS
      The client is `rainshadow`; its data lives in ~/Library/Application Support/rainshadow
      on macOS and in ~/.local/share/rainshadow ($XDG_DATA_HOME/rainshadow) on Linux.

      To run a relay server on this machine (`brew services start rainshadow`), set its public
      URL first; it listens on 127.0.0.1:7878 and needs TLS in front of it (for example
      `tailscale serve --bg 7878`). Creation links:
        RAINSHADOW_DB=#{var}/rainshadow/rainshadow.db rainshadow-server ticket --url https://…
      For anything long-running, the container image is the supported way (docker/README.md).
    EOS
  end

  service do
    run [opt_bin/"rainshadow-server", "--db", var/"rainshadow/rainshadow.db",
         "--listen", "127.0.0.1:7878"]
    keep_alive true
    working_dir var/"rainshadow"
    log_path var/"log/rainshadow-server.log"
    error_log_path var/"log/rainshadow-server.log"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/rainshadow-server --version") unless build.head?
    assert_match "rainshadow", shell_output("#{bin}/rainshadow --version")

    port = free_port
    db = testpath/"t.db"
    pid = spawn bin/"rainshadow-server", "--db", db, "--listen", "127.0.0.1:#{port}"
    begin
      sleep 2
      system bin/"rainshadow-server", "--listen", "127.0.0.1:#{port}", "health"
      assert_match "rainshadow://chat.example.org/create?v=",
        shell_output("#{bin}/rainshadow-server --db #{db} ticket --url https://chat.example.org")
      # Plain HTTP to another machine is refused.
      shell_output("#{bin}/rainshadow-server --db #{db} ticket --url http://10.0.0.1:7878", 1)
    ensure
      Process.kill("TERM", pid)
      Process.wait(pid)
    end
  end
end
