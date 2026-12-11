# Opt-in: run the browsers Playwright downloads (~/.cache/ms-playwright) on NixOS
# through nix-ld. Library lists follow the ubuntu24.04 entry of Playwright 1.56
# (playwright-core/lib/server/registry/nativeDeps.js).
{
  config,
  lib,
  pkgs,
  ...
}: let
  cfg = config.aiDevKit.browserQA;

  common = with pkgs; [
    alsa-lib
    at-spi2-core
    cairo
    dbus
    fontconfig
    freetype
    glib
    libx11
    libxcb
    libxcomposite
    libxdamage
    libxext
    libxfixes
    libxrandr
    pango
  ];

  # WebKit links libvpx.so.9 (the 1.14 series); nixpkgs moved past that ABI, so
  # this one builds from source.
  libvpx9 = pkgs.libvpx.overrideAttrs (_: {
    version = "1.14.1";
    src = pkgs.fetchFromGitHub {
      owner = "webmproject";
      repo = "libvpx";
      rev = "v1.14.1";
      hash = "sha256-Pfg7g4y/dqn2VKDQU1LnTJQSj1Tont9/8Je6ShDb2GQ=";
    };
  });

  libsFor = with pkgs; {
    chromium = [
      cups
      expat
      gtk3
      libdrm
      libgbm
      libGL
      libxkbcommon
      nspr
      nss
      udev
    ];
    firefox = [
      dbus-glib
      gdk-pixbuf
      gtk3
      libxcursor
      libxi
      libxrender
      libxt
      libxtst
    ];
    webkit = [
      brotli
      enchant
      flite
      gdk-pixbuf
      gst_all_1.gst-libav
      gst_all_1.gst-plugins-bad
      gst_all_1.gst-plugins-base
      gst_all_1.gst-plugins-good
      gst_all_1.gstreamer
      gtk4
      harfbuzz
      harfbuzzFull
      hyphen
      icu74
      lcms2
      libavif
      libdrm
      libepoxy
      libevent
      libgbm
      libgcrypt
      libGL
      libgpg-error
      libjpeg8
      libmanette
      libnotify
      libopus
      libpng
      libsecret
      libsoup_3
      libtasn1
      libvpx9
      libwebp
      libwpe
      libwpe-fdo
      libxkbcommon
      libxml2_13
      libxslt
      sqlite
      stdenv.cc.cc
      wayland
      woff2
      x264
    ];
  };

  arch =
    if pkgs.stdenv.hostPlatform.isAarch64
    then "arm64"
    else "x64";
in {
  options.aiDevKit.browserQA = {
    enable = lib.mkEnableOption "the system libraries Playwright's downloaded browsers need (nix-ld)";
    browsers = lib.mkOption {
      type = lib.types.listOf (lib.types.enum ["chromium" "firefox" "webkit"]);
      default = ["chromium" "firefox" "webkit"];
      description = "Playwright browsers to provide libraries for.";
    };
  };

  config = lib.mkIf cfg.enable {
    programs.nix-ld.enable = true;
    programs.nix-ld.libraries = lib.unique (common ++ lib.concatMap (b: libsFor.${b}) cfg.browsers);

    environment.sessionVariables = {
      # Playwright treats an unknown distro as ubuntu20.04, whose WebKit needs
      # sonames nixpkgs no longer ships.
      PLAYWRIGHT_HOST_PLATFORM_OVERRIDE = lib.mkDefault "ubuntu24.04-${arch}";
      # The host check runs plain `ldd`, which does not see nix-ld libraries.
      PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS = lib.mkDefault "1";
    };
  };
}
