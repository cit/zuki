{
  lib,
  rustPlatform,
  pkg-config,
  wrapGAppsHook4,
  adwaita-icon-theme,
  cairo,
  gdk-pixbuf,
  glib,
  gst_all_1,
  gtk4,
  gtksourceview5,
  libadwaita,
  libarchive,
  librsvg,
  pango,
  shared-mime-info,
  # Runtime tools, put on zuki's PATH.
  p7zip,
  fd,
  gnutar,
  gzip,
  bzip2,
  xz,
  poppler-utils,
  ripgrep,
  unzip,
  zip,
  zoxide,
  zstd,
}:

let
  # LibreOffice (office preview) is left out because of its size; zuki
  # uses `soffice` from the user's PATH when it is installed.
  runtimeTools = [
    p7zip
    fd
    gnutar
    gzip
    bzip2
    xz
    poppler-utils
    ripgrep
    unzip
    zip
    zoxide
    zstd
  ];
in
rustPlatform.buildRustPackage {
  pname = "zuki";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../LICENSE
      ../crates
      ../data
      ../src
      # Test fixtures of the preview crate.
      ../spikes
    ];
  };

  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [
    pkg-config
    wrapGAppsHook4
  ];

  buildInputs = [
    cairo
    gdk-pixbuf
    glib
    gst_all_1.gstreamer
    gst_all_1.gst-plugins-base
    gst_all_1.gst-plugins-good
    gst_all_1.gst-plugins-bad
    gtk4
    gtksourceview5
    libadwaita
    libarchive
    librsvg
    pango
  ];

  nativeCheckInputs = runtimeTools;
  cargoTestFlags = [ "--workspace" ];
  # The file type tests need the MIME database.
  preCheck = ''
    export XDG_DATA_DIRS="${shared-mime-info}/share''${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}"
  '';

  postInstall = ''
    id=io.github.cit.Zuki
    install -Dm644 data/$id.desktop -t $out/share/applications
    install -Dm644 data/$id.metainfo.xml -t $out/share/metainfo
    install -Dm644 data/zuki-logo.png $out/share/icons/hicolor/512x512/apps/$id.png
  '';

  # --suffix: tools and icon themes the user has installed win. The MIME
  # database decides file types (icons), so it must always be there.
  preFixup = ''
    gappsWrapperArgs+=(
      --suffix PATH : ${lib.makeBinPath runtimeTools}
      --suffix XDG_DATA_DIRS : ${shared-mime-info}/share:${adwaita-icon-theme}/share
    )
  '';

  meta = {
    description = "Native GTK4/libadwaita file manager with yazi's keyboard workflow";
    homepage = "https://github.com/cit/zuki";
    changelog = "https://github.com/cit/zuki/blob/main/CHANGELOG.md";
    license = lib.licenses.mit;
    mainProgram = "zuki";
    platforms = lib.platforms.linux;
  };
}
