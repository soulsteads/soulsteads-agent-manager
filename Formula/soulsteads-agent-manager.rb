require "shellwords"

class SoulsteadsAgentManager < Formula
  desc "Manage agent profiles and services across machines from one private console"
  homepage "https://github.com/soulsteads/soulsteads-agent-manager"
  license "Apache-2.0"
  version "0.2.0"

  on_macos do
    on_arm do
      url "https://github.com/soulsteads/soulsteads-agent-manager/releases/download/v0.2.0/soulsteads-agent-manager-v0.2.0-macos-arm64.tar.gz"
      sha256 "d1d8066027a811296483696d458a0c98e1b42fdd6aea14ab670b647f0307bce3"
    end
    on_intel do
      url "https://github.com/soulsteads/soulsteads-agent-manager/releases/download/v0.2.0/soulsteads-agent-manager-v0.2.0-macos-x86_64.tar.gz"
      sha256 "c5e6e61624dcd4f1ba2a1e711589e8701d6014ec689e936d7a6ee12a1e1a28d6"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/soulsteads/soulsteads-agent-manager/releases/download/v0.2.0/soulsteads-agent-manager-v0.2.0-linux-aarch64.tar.gz"
      sha256 "52b5c415b0681326f94d2474ae7510d6c6db7727a0e8ad0b68e8d1b47de960f8"
    end
    on_intel do
      url "https://github.com/soulsteads/soulsteads-agent-manager/releases/download/v0.2.0/soulsteads-agent-manager-v0.2.0-linux-x86_64.tar.gz"
      sha256 "ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511"
    end
  end

  head do
    url "https://github.com/soulsteads/soulsteads-agent-manager.git", branch: "main"
    depends_on "rust" => :build
  end

  def install
    if build.head?
      system "cargo", "install", *std_cargo_args
      pkgshare.install "LICENSE", "NOTICE", "README.md", "docs", "assets",
                       "Cargo.toml", "Formula", "install.sh"
    else
      bin.install "bin/soulsteads-agent-manager"
      pkgshare.install "LICENSE", "NOTICE", "CHANGELOG.md", "README.md",
                       "dependency-notices", "install.sh"
    end
  end

  test do
    manager = (bin/"soulsteads-agent-manager").to_s
    assert_match "serve", shell_output(Shellwords.join([manager, "--help"]))
    policy = testpath/"sample node.toml"
    policy.write <<~TOML
      id = "local"
      [[resource]]
      id = "console"
      kind = "manager"
      port = 7810
    TOML
    command = Shellwords.join([manager, "node", policy.to_s])
    result = pipe_output(command, '{"op":"inventory","node":"local"}', 0)
    assert_match '"kind":"manager"', result
    assert_match '"actions":[]', result
    %w[LICENSE NOTICE install.sh].each do |entry|
      assert_path_exists pkgshare/entry
    end
  end
end
