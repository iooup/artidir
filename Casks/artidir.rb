cask "artidir" do
  version "0.1.0"
  sha256 "5e85479f5cb6d60c76d72377527567d991b6c4130c27a87ddcc5333a20badc77"

  url "https://releases.artidir.com/mac/artidir-#{version}.dmg"
  name "artidir"
  desc "Home for the apps and documents that agents make"
  homepage "https://artidir.com/"

  livecheck do
    url "https://releases.artidir.com/mac/artidir.xml"
    strategy :sparkle, &:short_version
  end

  auto_updates true
  depends_on arch: :arm64
  depends_on macos: :sequoia

  app "artidir.app"

  uninstall quit: "com.artidir.app"

  zap trash: [
    "~/Library/Caches/com.artidir.app",
    "~/Library/HTTPStorages/com.artidir.app",
    "~/Library/HTTPStorages/com.artidir.app.binarycookies",
    "~/Library/Preferences/com.artidir.app.plist",
  ]
end
