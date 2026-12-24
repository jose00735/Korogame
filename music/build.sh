#!/usr/bin/env bash
# Builds korogame-music from Kororythm's own source.   build.sh <kororythm source> <program to make> [download]
#   download   only fetches the Go parts it needs, for a build without the network
set -euo pipefail
here="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"; to="$(realpath -m "$2")"; cd "$1/desktop"
export CGO_ENABLED=0 GOFLAGS="-buildvcs=false -trimpath" GOTOOLCHAIN=local
if [ "${3:-}" = download ]; then go mod download; exit; fi
patch() { # file, text that must be there, sed command
    grep -qF -- "$2" "$1" || { echo "error: Kororythm changed: $1 has no '$2'" >&2; exit 1; }
    sed -i "$3" "$1"
}
if [ ! -e cmd/korogame-music ]; then
    mkdir cmd/korogame-music
    # Real sound on Linux, where Kororythm itself has only a silent clock.
    patch internal/audio/output_other.go '//go:build !windows' 's|^//go:build !windows|//go:build !windows \&\& !linux|'
    # More formats, and YouTube.
    patch internal/audio/decoder.go 'return nil, fmt.Errorf("unsupported file type: %s", filepath.Ext(path))' 's|return nil, fmt.Errorf("unsupported file type: %s", filepath.Ext(path))|return openOther(path)|'
    patch internal/audio/decoder.go 'return Info{}, fmt.Errorf("unsupported file type")' 's|return Info{}, fmt.Errorf("unsupported file type")|return probeOther(path)|'
    sed -i '/^\t"fmt"$/d' internal/audio/decoder.go
    patch internal/library/scan.go 'case ".flac", ".mp3":' '/case ".flac", ".mp3":/,/^}/ s|return false|return audio.Others[strings.ToLower(filepath.Ext(path))]|'
    patch internal/library/library.go 't, ok := l.tracks[id]' '/^func (l \*Library) Get(/,/^}/ s|^\treturn t, ok|\tif !ok {\n\t\treturn fromWeb(id)\n\t}\n\treturn t, ok|'
fi
cp "$here/audio_korogame.go" internal/audio/korogame.go
cp "$here/library_korogame.go" internal/library/korogame.go
cp "$here/main.go" cmd/korogame-music/main.go
go build -ldflags "-s -w" -o "$to" ./cmd/korogame-music
