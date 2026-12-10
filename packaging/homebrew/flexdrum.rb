# Template for Casks/flexdrum.rb in narrowstacks/homebrew-flexdrum; tools/release/homebrew.sh fills
# in @VERSION@ and @SHA256@ for each release. See docs/releasing.md.
cask "flexdrum" do
  version "@VERSION@"
  sha256 "@SHA256@"

  url "https://github.com/narrowstacks/flexdrum/releases/download/v#{version}/Flexdrum-#{version}-macos.dmg"
  name "Flexdrum"
  desc "Scanning and film conversion for Flextight scanners"
  homepage "https://github.com/narrowstacks/flexdrum"

  livecheck do
    url "https://github.com/narrowstacks/flexdrum/releases/latest/download/appcast.xml"
    strategy :sparkle, &:short_version
  end

  # Sparkle updates the app in place, so brew upgrade leaves it alone (unless --greedy).
  auto_updates true
  conflicts_with cask: "flexctl"
  depends_on :macos

  app "Flexdrum.app"
  binary "#{appdir}/Flexdrum.app/Contents/MacOS/flexctl"

  zap trash: [
    "~/Library/Application Support/Flexdrum",
    "~/Library/Caches/Flexdrum",
    "~/Library/Preferences/org.flexdrum.app.plist",
  ]
end
