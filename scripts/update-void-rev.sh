#!/bin/sh
# Finds the newest void-packages commit on master whose recipes match Void's mirror for every
# dependency of feed/base-packages, and updates VOID_PACKAGES_REV in versions.env if it differs.
set -eu
. "$(dirname "$0")/lib.sh"
ensure_builder

new_rev=$(docker run --rm -v "$root:/src:ro" "$BUILDER" sh -s <<'EOF'
set -eu
vp=/work/void-packages
git -C "$vp" fetch -q --depth=200 origin master
cp -r /src/packages/* "$vp/srcpkgs/"
cd "$vp"

PKGS=$(sed -e 's/#.*//' -e '/^[[:space:]]*$/d' /src/feed/base-packages)
own=$(ls /src/packages)
host_arch=$(xbps-uhelper arch)

candidates=$(
	{
		git -C "$vp" rev-parse origin/master
		for ago in "6 hours ago" "12 hours ago" "24 hours ago" "48 hours ago"; do
			git -C "$vp" log -n 1 --first-parent --before="$ago" --format=%H origin/master
		done
	} | awk '!seen[$0]++'
)

for rev in $candidates; do
	git -C "$vp" checkout -q "$rev"
	cp -r /src/packages/* "$vp/srcpkgs/"
	deps=$(for pkg in $PKGS; do ./xbps-src -a aarch64 show-build-deps "$pkg"; done | grep -vxF "$own" | sort -u)
	host_deps=$(for pkg in $PKGS; do ./xbps-src -a aarch64 show-hostmakedepends "$pkg"; done | grep -vxF "$own" | sort -u)
	target_deps=$(printf '%s\n' $deps | grep -vxF "${host_deps:-/}" || true)
	host_deps="$host_deps cross-$(./xbps-src -a aarch64 show-var XBPS_CROSS_TRIPLET)"
	if /src/scripts/_void-drift.sh repo "$host_arch" $host_deps >/dev/null 2>&1 &&
		/src/scripts/_void-drift.sh repo aarch64 $target_deps >/dev/null 2>&1; then
		printf '%s\n' "$rev"
		exit 0
	fi
done
exit 1
EOF
)

if [ -z "$new_rev" ]; then
	echo "no drift-free void-packages commit found" >&2
	exit 1
fi

if [ "$new_rev" = "$VOID_PACKAGES_REV" ]; then
	echo "VOID_PACKAGES_REV is already up to date ($VOID_PACKAGES_REV)"
	exit 0
fi

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
sed "s/^VOID_PACKAGES_REV=.*/VOID_PACKAGES_REV=$new_rev/" "$root/versions.env" > "$tmp"
mv "$tmp" "$root/versions.env"
echo "updated VOID_PACKAGES_REV: $VOID_PACKAGES_REV -> $new_rev"
