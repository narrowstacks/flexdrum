# Template for Casks/flexctl.rb in narrowstacks/homebrew-flexdrum; tools/release/homebrew.sh fills
# in @VERSION@ and @SHA256@ for each release. See docs/releasing.md.
cask "flexctl" do
  version "@VERSION@"
  sha256 "@SHA256@"

  url "https://github.com/narrowstacks/flexdrum/releases/download/v#{version}/flexctl-#{version}-macos.zip"
  name "flexctl"
  desc "Command-line scanning and conversion for Flextight scanners"
  homepage "https://github.com/narrowstacks/flexdrum"

  livecheck do
    url :url
    strategy :github_latest
  end

  # Flexdrum.app carries flexctl too and links it.
  conflicts_with cask: "flexdrum"
  depends_on :macos

  binary "flexctl"

  zap trash: "~/Library/Application Support/Flexdrum"
end
