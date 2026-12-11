# Flake check for nix/browser-qa.nix: the module evaluates in a NixOS system and
# its nix-ld libraries provide every soname Playwright's ubuntu24.04 builds list.
{
  nixpkgs,
  system,
}: let
  inherit (nixpkgs) lib;
  pkgs = nixpkgs.legacyPackages.${system};

  eval = browserQA:
    (lib.nixosSystem {
      modules = [
        ./browser-qa.nix
        {
          nixpkgs.hostPlatform = system;
          system.stateVersion = "25.11";
          aiDevKit = {inherit browserQA;};
        }
      ];
    }).config;
  on = eval {enable = true;};
  off = eval {};
  chromiumOnly = eval {
    enable = true;
    browsers = ["chromium"];
  };
  names = c: map lib.getName c.programs.nix-ld.libraries;

  # Same shape as the env the NixOS nix-ld module builds.
  libs = pkgs.buildEnv {
    name = "browser-qa-libs";
    paths = map lib.getLib on.programs.nix-ld.libraries;
    pathsToLink = ["/lib"];
    ignoreCollisions = true;
  };

  # Keys of `lib2package` for ubuntu24.04-x64, plus Chromium's expat and udev.
  sonames = [
    "libX11-xcb.so.1"
    "libX11.so.6"
    "libXcomposite.so.1"
    "libXcursor.so.1"
    "libXdamage.so.1"
    "libXext.so.6"
    "libXfixes.so.3"
    "libXi.so.6"
    "libXrandr.so.2"
    "libXrender.so.1"
    "libasound.so.2"
    "libatk-1.0.so.0"
    "libatk-bridge-2.0.so.0"
    "libatomic.so.1"
    "libatspi.so.0"
    "libavif.so.16"
    "libcairo-gobject.so.2"
    "libcairo.so.2"
    "libcups.so.2"
    "libdbus-1.so.3"
    "libdrm.so.2"
    "libenchant-2.so.2"
    "libepoxy.so.0"
    "libevent-2.1.so.7"
    "libexpat.so.1"
    "libflite.so.1"
    "libflite_cmu_grapheme_lang.so.1"
    "libflite_cmu_grapheme_lex.so.1"
    "libflite_cmu_indic_lang.so.1"
    "libflite_cmu_indic_lex.so.1"
    "libflite_cmu_time_awb.so.1"
    "libflite_cmu_us_awb.so.1"
    "libflite_cmu_us_kal.so.1"
    "libflite_cmu_us_kal16.so.1"
    "libflite_cmu_us_rms.so.1"
    "libflite_cmu_us_slt.so.1"
    "libflite_cmulex.so.1"
    "libflite_usenglish.so.1"
    "libfontconfig.so.1"
    "libfreetype.so.6"
    "libgbm.so.1"
    "libgdk-3.so.0"
    "libgdk_pixbuf-2.0.so.0"
    "libgio-2.0.so.0"
    "libGLESv2.so.2"
    "libglib-2.0.so.0"
    "libgmodule-2.0.so.0"
    "libgobject-2.0.so.0"
    "libgstallocators-1.0.so.0"
    "libgstapp-1.0.so.0"
    "libgstaudio-1.0.so.0"
    "libgstbase-1.0.so.0"
    "libgstcodecparsers-1.0.so.0"
    "libgstfft-1.0.so.0"
    "libgstgl-1.0.so.0"
    "libgstpbutils-1.0.so.0"
    "libgstreamer-1.0.so.0"
    "libgsttag-1.0.so.0"
    "libgstvideo-1.0.so.0"
    "libgtk-3.so.0"
    "libgtk-4.so.1"
    "libharfbuzz-icu.so.0"
    "libharfbuzz.so.0"
    "libhyphen.so.0"
    "libicudata.so.74"
    "libicui18n.so.74"
    "libicuuc.so.74"
    "libjpeg.so.8"
    "liblcms2.so.2"
    "libmanette-0.2.so.0"
    "libnspr4.so"
    "libnss3.so"
    "libnssutil3.so"
    "libopus.so.0"
    "libpango-1.0.so.0"
    "libpangocairo-1.0.so.0"
    "libpng16.so.16"
    "libsecret-1.so.0"
    "libsmime3.so"
    "libsoup-3.0.so.0"
    "libudev.so.1"
    "libvpx.so.9"
    "libwayland-client.so.0"
    "libwayland-egl.so.1"
    "libwayland-server.so.0"
    "libwebp.so.7"
    "libwebpdemux.so.2"
    "libwoff2dec.so.1.0.2"
    "libx264.so"
    "libxcb-shm.so.0"
    "libxcb.so.1"
    "libxkbcommon.so.0"
    "libxml2.so.2"
    "libxslt.so.1"
  ];
in
  assert on.programs.nix-ld.enable;
  assert !off.programs.nix-ld.enable;
  assert lib.elem "gtk4" (names on); # WebKit only
  assert !(lib.elem "gtk4" (names chromiumOnly));
  assert on.environment.sessionVariables ? PLAYWRIGHT_HOST_PLATFORM_OVERRIDE;
  assert !(off.environment.sessionVariables ? PLAYWRIGHT_HOST_PLATFORM_OVERRIDE);
    pkgs.runCommand "browser-qa-sonames" {} ''
      missing=0
      for so in ${toString sonames}; do
        if [ ! -e "${libs}/lib/$so" ]; then
          echo "missing: $so"
          missing=1
        fi
      done
      [ "$missing" = 0 ]
      touch $out
    ''
