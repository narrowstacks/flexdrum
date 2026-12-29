# Template for Casks/flexctl.rb in narrowstacks/homebrew-flexdrum; tools/release/homebrew.sh fills
# in @VERSION@ and the @SHA256_...@ hashes for each release. See docs/releasing.md.
cask "flexctl" do
  arch arm: "aarch64", intel: "x86_64"

  version "@VERSION@"
  sha256 arm:          "@SHA256_MACOS@",
         intel:        "@SHA256_MACOS@",
         arm64_linux:  "@SHA256_LINUX_AARCH64@",
         x86_64_linux: "@SHA256_LINUX_X86_64@"

  on_macos do
    url "https://github.com/narrowstacks/flexdrum/releases/download/v#{version}/flexctl-#{version}-macos.zip"

    # Flexdrum.app carries flexctl too and links it.
    conflicts_with cask: "flexdrum"

    zap trash: "~/Library/Application Support/Flexdrum"
  end
  on_linux do
    url "https://github.com/narrowstacks/flexdrum/releases/download/v#{version}/flexctl-#{version}-linux-#{arch}.zip"

    zap trash: "~/.config/Flexdrum"

    caveats <<~EOS
      To reach a scanner on this computer without root, run this once:
        curl -fsSL https://raw.githubusercontent.com/narrowstacks/flexdrum/v#{version}/packaging/linux/scanner-access.sh \\
          | sudo sh -s -- v#{version}
    EOS
  end

  name "flexctl"
  desc "Command-line scanning and conversion for Flextight scanners"
  homepage "https://github.com/narrowstacks/flexdrum"

  livecheck do
    url :url
    strategy :github_latest
  end

  binary "flexctl"
end
