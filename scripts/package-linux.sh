#!/usr/bin/env bash
# 本地打包，不安装、不修改 udev 规则或当前用户的配置。
set -euo pipefail
cd "$(dirname "$0")/.."
profile=${1:-release}
case "$profile" in
  release) flags=(--release) ;;
  debug) flags=() ;;
  *) echo 'Usage: bash scripts/package-linux.sh [release|debug]' >&2; exit 2 ;;
esac
[[ $(uname -s) == Linux ]] || { echo 'Requires Linux' >&2; exit 1; }
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked "${flags[@]}" -p strokeflow-linux -p strokeflow-settings-gpui -p strokeflow-cli
bin="$CARGO_TARGET_DIR/$profile"
version=$("$bin/strokeflow-linux" --version | awk '{print $2}')
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
name="strokeflow-linux-v$version-$(uname -m)-$profile"
mkdir -p dist
stage=$(mktemp -d dist/.staging-XXXXXXXX)
trap 'rm -rf -- "$stage"' EXIT
root="$stage/$name"
mkdir -p "$root/packaging"
install -s -m755 "$bin/strokeflow-linux" "$bin/strokeflow-gpui" "$bin/strokeflow-cli" "$root/"
test -s skills/strokeflow/SKILL.md
mkdir "$root/skills"
cp -R skills/strokeflow "$root/skills/"
install -m644 LICENSE ACKNOWLEDGMENTS.md strokeflow-linux/README.md "$root/"
install -m644 strokeflow-linux/packaging/{70-strokeflow-input.rules,strokeflow-linux.service} "$root/packaging/"
tar -C "$stage" -czf "$stage/$name.tar.gz" "$name"
mv "$stage/$name.tar.gz" dist/
(cd dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256" && sha256sum -c "$name.tar.gz.sha256")
