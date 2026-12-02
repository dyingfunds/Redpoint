#!/bin/sh
# Builds Redpoint and installs it. The window is installed for you alone. The small helper that changes
# hardware settings, its password prompt and two services need root, so this asks for your password.
#
#   ./install.sh              build and install
#   ./install.sh --build      only build
#   ./install.sh --uninstall  put every setting Redpoint changed back to its default, then remove it all
set -eu
cd "$(dirname "$0")"

bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
build="${XDG_CACHE_HOME:-$HOME/.cache}/redpoint-build"
app="$data/applications/redpoint.desktop"
icons="$data/icons/hicolor"
helper=/usr/local/libexec/redpoint-helper
policy=/usr/share/polkit-1/actions/org.dyingfunds.redpoint.policy
units=/etc/systemd/system

refresh() {
    update-desktop-database "$data/applications" >/dev/null 2>&1 || true
    gtk-update-icon-cache -q -t "$icons" >/dev/null 2>&1 || true
}

case "${1:-}" in
--uninstall)
    echo "Putting Redpoint's settings back to their defaults. This needs your password."
    if [ -x "$helper" ]; then
        sudo "$helper" reset || echo "Some settings could not be reset (see above). Everything else was." >&2
    fi
    sudo systemctl disable --now redpoint-fan.service redpoint-apply.service >/dev/null 2>&1 || true
    sudo rm -f "$helper" "$policy" "$units/redpoint-apply.service" "$units/redpoint-fan.service"
    sudo rmdir /etc/redpoint 2>/dev/null || true
    sudo systemctl daemon-reload
    rm -f "$bin/redpoint" "$app" "$icons/scalable/apps/redpoint.svg" "$icons/256x256/apps/redpoint.png"
    rm -rf "$build"
    refresh
    echo "Redpoint is gone, and what it changed is back to normal. If fan control was allowed, that ends at the"
    echo "next restart. Your window settings are still in ${XDG_CONFIG_HOME:-$HOME/.config}/redpoint."
    exit
    ;;
"" | --build) ;;
*)
    echo "usage: ./install.sh [--build | --uninstall]" >&2
    exit 2
    ;;
esac

PATH="$PATH:$HOME/.cargo/bin"
if ! command -v cargo >/dev/null; then
    echo "Redpoint needs Rust to build. Get it from https://rustup.rs and run this again." >&2
    exit 1
fi

# A copy cloned from GitHub checks for updates wherever it was cloned from.
if [ -z "${REDPOINT_REPO:-}" ] && [ -d .git ]; then
    case "$(git remote get-url origin 2>/dev/null || true)" in
    *github.com[/:]*) REDPOINT_REPO=$(git remote get-url origin | sed 's|.*github\.com[/:]||; s|\.git$||') ;;
    esac
fi
[ -n "${REDPOINT_REPO:-}" ] && export REDPOINT_REPO

# Building outside this folder keeps it clean, and the remap keeps your paths out of the programs.
CARGO_TARGET_DIR="$build" CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build" \
    cargo build --release --locked --workspace
[ "${1:-}" = --build ] && exit

# The window, for you.
mkdir -p "$bin" "$data/applications" "$icons/scalable/apps" "$icons/256x256/apps"
# Replace the file instead of writing into it, so a running Redpoint is not disturbed.
cp "$build/release/redpoint" "$bin/redpoint.new"
chmod 755 "$bin/redpoint.new"
mv -f "$bin/redpoint.new" "$bin/redpoint"
cp assets/icon.svg "$icons/scalable/apps/redpoint.svg"
cp assets/icon.png "$icons/256x256/apps/redpoint.png"
# Launchers do not always look in ~/.local/bin.
while IFS= read -r line; do
    case "$line" in
    Exec=*) printf 'Exec="%s"\n' "$bin/redpoint" ;;
    *) printf '%s\n' "$line" ;;
    esac
done <packaging/redpoint.desktop >"$app"
refresh

# The helper and what goes with it, for the whole system.
echo "Installing the helper, its password prompt and services. This needs your password."
sudo install -D -m 755 -o root -g root "$build/release/redpoint-helper" "$helper"
sudo install -D -m 644 -o root -g root packaging/org.dyingfunds.redpoint.policy "$policy"
sudo install -D -m 644 -o root -g root packaging/redpoint-apply.service "$units/redpoint-apply.service"
sudo install -D -m 644 -o root -g root packaging/redpoint-fan.service "$units/redpoint-fan.service"
sudo systemctl daemon-reload
sudo systemctl enable --quiet redpoint-apply.service
# A running fan curve picks up the new helper.
if systemctl is-active --quiet redpoint-fan.service; then
    sudo systemctl restart redpoint-fan.service
fi
echo "Done. Open Redpoint from your app menu, or run: $bin/redpoint"
