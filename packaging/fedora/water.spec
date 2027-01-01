# Package the Ubuntu 22.04 build without stripping or modifying its binaries.
%global __os_install_post %{nil}
%global _build_id_links none
%global debug_package %{nil}

Name:           water
Version:        %{water_version}
Release:        1
Summary:        Unofficial Steam client written in Rust
License:        MIT
URL:            https://github.com/Autowaffle/Water
Source0:        Water-Linux-x86_64.tar.gz
ExclusiveArch:  x86_64
Requires:       libglvnd-glx, libxkbcommon, libxkbcommon-x11
Requires:       libX11, libXcursor, libXi, libXrandr, libwayland-client
Recommends:     (ffmpeg-free or ffmpeg)
Recommends:     pulseaudio-libs

%description
Water is a native Steam client with store, library, downloads, friends
and chat, and game launching with Steam features.

%prep
%setup -q -n Water-Linux-x86_64

%install
install -d "%{buildroot}/opt/water" "%{buildroot}%{_bindir}"
install -pm755 water steamhost libVkLayer_water_overlay.so libwater_htmlsurface.so water-html-helper "%{buildroot}/opt/water/"
if [ -f libSDL3.so.0 ]; then
    install -pm755 libSDL3.so.0 "%{buildroot}/opt/water/"
fi
for dll in steamclient64.dll steamclient32.dll; do
    if [ -f "$dll" ]; then
        install -pm644 "$dll" "%{buildroot}/opt/water/"
    fi
done
ln -s ../../opt/water/water "%{buildroot}%{_bindir}/water"
install -Dm644 icon-256.png "%{buildroot}%{_datadir}/icons/hicolor/256x256/apps/water.png"
install -Dm644 /dev/stdin "%{buildroot}%{_datadir}/applications/water.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Water
GenericName=Steam client
Comment=Unofficial Steam client written in Rust
Exec=water
Icon=water
Terminal=false
Categories=Game;
StartupWMClass=SteamInRust
DESKTOP

%files
%license LICENSE
%doc README.md
/opt/water/
%{_bindir}/water
%{_datadir}/applications/water.desktop
%{_datadir}/icons/hicolor/256x256/apps/water.png
