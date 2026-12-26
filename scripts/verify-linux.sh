#!/usr/bin/env bash
# 仅检查本地构建的归档，使用临时配置，不启动托盘、窗口或输入抓取。
set -euo pipefail
archive=${1:?Usage: bash scripts/verify-linux.sh dist/strokeflow-linux-*.tar.gz}
(cd "$(dirname "$archive")" && sha256sum -c "$(basename "$archive").sha256")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
tar -xzf "$archive" -C "$work" --strip-components=1
test -s "$work/skills/strokeflow/SKILL.md"
diff -r "$(dirname "$0")/../skills/strokeflow" "$work/skills/strokeflow"
cd "$work"
for exe in strokeflow-linux strokeflow-gpui strokeflow-cli; do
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
./strokeflow-cli --help > cli-help.log
test -s cli-help.log
# config validate 只读配置：退出码必须与 JSON 里的 valid 一致，标准输出必须是纯 JSON。
cli_status=0
./strokeflow-cli --config "$STROKEFLOW_CONFIG" --json config validate > validation.json || cli_status=$?
python3 - "$cli_status" <<'PY'
import json, sys
status = int(sys.argv[1])
with open('validation.json', encoding='utf-8') as handle:
    report = json.load(handle)
assert 'revision' in report, report
if status == 0:
    assert report.get('valid') is True, report
else:
    assert report.get('valid') is False or 'error' in report, report
PY
grep -q '新建了默认配置' first.log
./strokeflow-linux check-config > second.log
grep -q '状态：已加载' second.log
printf '[broken\n' > "$STROKEFLOW_CONFIG"
cp "$STROKEFLOW_CONFIG" invalid.toml
if ./strokeflow-linux check-config > failure.log 2>&1; then exit 1; fi
grep -q '安全空配置' failure.log
cmp invalid.toml "$STROKEFLOW_CONFIG"
echo 'Linux 归档、运行依赖和隔离配置检查通过'
