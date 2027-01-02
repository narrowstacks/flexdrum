# Template for Casks/flexdrum.rb in narrowstacks/homebrew-flexdrum; tools/release/homebrew.sh fills
# in @VERSION@ and the @SHA256_...@ hashes for each release. See docs/releasing.md.
cask "flexdrum" do
  arch arm: "aarch64", intel: "x86_64"

  version "@VERSION@"
  sha256 arm:          "@SHA256_MACOS@",
         intel:        "@SHA256_MACOS@",
         arm64_linux:  "@SHA256_LINUX_AARCH64@",
         x86_64_linux: "@SHA256_LINUX_X86_64@"

  on_macos do
    url "https://github.com/narrowstacks/flexdrum/releases/download/v#{version}/Flexdrum-#{version}-macos.dmg"

    livecheck do
      url "https://github.com/narrowstacks/flexdrum/releases/latest/download/appcast.xml"
      strategy :sparkle, &:short_version
    end

    # Sparkle updates the app in place, so brew upgrade leaves it alone (unless --greedy).
    auto_updates true
    conflicts_with cask: "flexctl"

    app "Flexdrum.app"
    binary "#{appdir}/Flexdrum.app/Contents/MacOS/flexctl"

    # The launchctl entries start the scanner sharing at login. Not under `uninstall`, which an
    # upgrade runs too: that would turn the sharing off.
    zap launchctl: [
          "org.flexdrum.app.host",
          "org.flexdrum.host-service",
        ],
        quit:      "org.flexdrum.app.host",
        trash:     [
          "~/Library/Application Support/Flexdrum",
          "~/Library/Caches/Flexdrum",
          "~/Library/Preferences/org.flexdrum.app.plist",
        ]
  end
  on_linux do
    # The AppImage has no updater of its own (the app only says when a release is out), so
    # brew upgrade updates it. flexctl comes from its own cask, as the AppImage cannot link it;
    # that cask's caveats give the command for scanner access.
    url "https://github.com/narrowstacks/flexdrum/releases/download/v#{version}/Flexdrum-#{version}-linux-#{arch}.AppImage"

    livecheck do
      url :url
      strategy :github_latest
    end

    depends_on cask: "narrowstacks/flexdrum/flexctl"

    app_image "Flexdrum-#{version}-linux-#{arch}.AppImage", target: "Flexdrum.AppImage"

    zap trash: [
      "~/.cache/Flexdrum",
      "~/.config/Flexdrum",
    ]
  end

  name "Flexdrum"
  desc "Scanning and film conversion for Flextight scanners"
  homepage "https://github.com/narrowstacks/flexdrum"
end
