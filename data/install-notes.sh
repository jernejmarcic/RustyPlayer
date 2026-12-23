#!/bin/sh
# Prints the install commands for the release notes: sh data/install-notes.sh 0.8.0
name="RustyPlayer-$1-x86_64"
url="https://github.com/jernejmarcic/RustyPlayer/releases/download/v$1"
cat <<END
## Install

For 64-bit PCs (x86_64). You also need [your own TIDAL client ID and secret](https://github.com/jernejmarcic/RustyPlayer#add-your-tidal-client).

**AppImage**

\`\`\`bash
curl -LO $url/$name.AppImage
chmod +x $name.AppImage
./$name.AppImage
\`\`\`

**Flatpak**

\`\`\`bash
curl -LO $url/$name.flatpak
flatpak install --user ./$name.flatpak
flatpak run io.github.jernejmarcic.RustyPlayer
\`\`\`
END
