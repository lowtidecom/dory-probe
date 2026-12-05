#!/bin/sh
# Writes generated/probe/version.h (PROBE_VERSION, the commit the firmware was built from) in the current
# directory, which is the build directory. The commit is the source tree's, so git runs there, not here (it
# used to run here, outside any repo, and came out empty).
# A worktree made on Windows has a .git file saying "gitdir: C:/...", which git in WSL can't follow, so then
# HEAD is read by hand: the C: path as /mnt/c, the ref in the worktree's dir or the common dir, or packed-refs.
# DORY_VERSION in the environment overrides all of it.
src="$(cd "$(dirname "$0")" && pwd)"

from_git_files() {
    top="$(cd "$src/.." && pwd)"
    [ -f "$top/.git" ] || return 1
    gd="$(sed -n 's/^gitdir: *//p' "$top/.git" | tr -d '\r')"
    case "$gd" in
        [A-Za-z]:/*) gd="/mnt/$(echo "$gd" | cut -c1 | tr 'A-Z' 'a-z')/$(echo "$gd" | cut -c4-)" ;;
    esac
    [ -f "$gd/HEAD" ] || return 1
    common="$gd"
    if [ -f "$gd/commondir" ]; then
        c="$(tr -d '\r' < "$gd/commondir")"
        case "$c" in /*) common="$c" ;; *) common="$gd/$c" ;; esac
    fi
    head="$(tr -d '\r' < "$gd/HEAD")"
    case "$head" in
        "ref: "*)
            ref="${head#ref: }"
            for f in "$gd/$ref" "$common/$ref"; do
                [ -f "$f" ] && { cut -c1-7 < "$f"; return 0; }
            done
            sha="$(grep " $ref\$" "$common/packed-refs" 2>/dev/null | cut -c1-7)"
            [ -n "$sha" ] && { echo "$sha"; return 0; }
            return 1 ;;
        *) echo "$head" | cut -c1-7 ;;
    esac
}

VERSION="$DORY_VERSION"
if [ -z "$VERSION" ] && command -v git >/dev/null 2>&1; then
    VERSION="$(git -C "$src" describe --exact-match --tags 2>/dev/null || git -C "$src" rev-parse --short=7 HEAD 2>/dev/null)"
    # firmware sources with changes not committed aren't that commit
    if [ -n "$VERSION" ] && ! git -C "$src" diff --quiet HEAD -- . 2>/dev/null; then
        VERSION="$VERSION-dirty"
    fi
fi
[ -z "$VERSION" ] && VERSION="$(from_git_files)"
[ -z "$VERSION" ] && VERSION="unknown"

mkdir -p generated/probe
cat > generated/probe/version.h.new << EOF
#ifndef _PROBE_VERSION_H
#define _PROBE_VERSION_H

#define PROBE_VERSION "${VERSION}"

#endif
EOF
# only touch the header when it changes, so a rebuild with nothing new doesn't recompile
if cmp -s generated/probe/version.h.new generated/probe/version.h; then
    rm generated/probe/version.h.new
else
    mv generated/probe/version.h.new generated/probe/version.h
fi
echo "PROBE_VERSION ${VERSION}"
