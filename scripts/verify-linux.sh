#!/usr/bin/env bash
# 仅检查本地构建的归档，使用临时配置，不启动托盘、窗口或输入抓取。
set -euo pipefail
archive=${1:?Usage: bash scripts/verify-linux.sh dist/strokeflow-linux-*.tar.gz}
(cd "$(dirname "$archive")" && sha256sum -c "$(basename "$archive").sha256")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
tar -xzf "$archive" -C "$work" --strip-components=1
cd "$work"
for exe in strokeflow-linux strokeflow-gpui; do
    test -x "$exe"
    ldd "./$exe" > "$exe.libs"
    if grep 'not found' "$exe.libs"; then exit 1; fi
done
./strokeflow-gpui --help | grep -q -- '--settings'
test -s packaging/70-strokeflow-input.rules
test -s packaging/strokeflow-linux.service
test -s LICENSE
export STROKEFLOW_CONFIG="$work/test/config.toml"
./strokeflow-linux check-config > first.log
test -s "$STROKEFLOW_CONFIG"
grep -q '新建了默认配置' first.log
./strokeflow-linux check-config > second.log
grep -q '状态：已加载' second.log
printf '[broken\n' > "$STROKEFLOW_CONFIG"
cp "$STROKEFLOW_CONFIG" invalid.toml
if ./strokeflow-linux check-config > failure.log 2>&1; then exit 1; fi
grep -q '安全空配置' failure.log
cmp invalid.toml "$STROKEFLOW_CONFIG"
echo 'Linux 归档、运行依赖和隔离配置检查通过'
