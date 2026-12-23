#!/bin/sh
# Opens the GUI. Used by the AppImage and the Flatpak
exec "$(dirname "$(readlink -f "$0")")/rustyplayer" gui
