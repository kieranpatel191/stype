#!/usr/bin/env bash
# 校验或按需恢复不入 Git 的大体积原生构建依赖：
# 1. build-deps/sherpa-onnx-archives/sherpa-onnx-v1.13.3-osx-arm64-static-lib.tar.bz2
# 2. openless-all/app/src-tauri/resources/tts/melo-zh-en/ (MeloTTS zh_en 模型)
# 3. openless-all/app/src-tauri/vendor/qwen-asr/qwen_asr.c
#
# 用法：
#   ./scripts/ensure-native-deps.sh --check     # 仅校验（默认）
#   ./scripts/ensure-native-deps.sh --download  # 缺失时自动从官方 Release 下载并校验

set -euo pipefail

MODE="${1:---check}"
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"

SHERPA_DIR="$REPO_ROOT/build-deps/sherpa-onnx-archives"
SHERPA_FILE="sherpa-onnx-v1.13.3-osx-arm64-static-lib.tar.bz2"
SHERPA_PATH="$SHERPA_DIR/$SHERPA_FILE"
SHERPA_SHA256="8a524849ea13db3abe667f5f785280b2396dee17856c912e22cb24d0344b9a5a"
SHERPA_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.13.3/$SHERPA_FILE"

TTS_PARENT="$REPO_ROOT/openless-all/app/src-tauri/resources/tts"
TTS_DIR="$TTS_PARENT/melo-zh-en"
TTS_MODEL="$TTS_DIR/model.onnx"
TTS_EXPECTED_BYTES=170429550
TTS_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-melo-tts-zh_en.tar.bz2"

QWEN_SRC="$REPO_ROOT/openless-all/app/src-tauri/vendor/qwen-asr/qwen_asr.c"

sha256_of() {
  shasum -a 256 "$1" | awk '{print $1}'
}

missing=0

# 1. Qwen3-ASR C 源码（已随主仓跟踪）
if [ ! -s "$QWEN_SRC" ]; then
  echo "✗ 缺少本地 ASR C 源码: $QWEN_SRC" >&2
  missing=1
else
  echo "✓ vendor/qwen-asr C 源码存在"
fi

# 2. sherpa-onnx macOS arm64 静态库归档
if [ -f "$SHERPA_PATH" ] && [ "$(sha256_of "$SHERPA_PATH")" = "$SHERPA_SHA256" ]; then
  echo "✓ sherpa-onnx 静态库归档校验通过 ($SHERPA_FILE)"
elif [ "$MODE" = "--download" ]; then
  echo "▶ 下载 $SHERPA_FILE ..."
  mkdir -p "$SHERPA_DIR"
  tmp="$SHERPA_PATH.part"
  curl -fL --retry 3 -o "$tmp" "$SHERPA_URL"
  actual="$(sha256_of "$tmp")"
  if [ "$actual" != "$SHERPA_SHA256" ]; then
    rm -f "$tmp"
    echo "✗ SHA-256 校验失败: 期望 $SHERPA_SHA256, 实际 $actual" >&2
    exit 1
  fi
  mv -f "$tmp" "$SHERPA_PATH"
  echo "✓ sherpa-onnx 静态库归档下载并校验完成"
else
  echo "✗ 缺少或损坏: $SHERPA_PATH (可运行 ./scripts/ensure-native-deps.sh --download 自动拉取)" >&2
  missing=1
fi

# 3. MeloTTS 本地朗读模型（可选但正式打包推荐具备；缺失时运行时会自动回退 macOS 系统音色）
if [ -f "$TTS_MODEL" ] && [ "$(stat -f%z "$TTS_MODEL")" -eq "$TTS_EXPECTED_BYTES" ]; then
  echo "✓ MeloTTS 本地模型完整 (model.onnx = ${TTS_EXPECTED_BYTES} bytes)"
elif [ "$MODE" = "--download" ]; then
  echo "▶ 下载 MeloTTS 模型 (vits-melo-tts-zh_en.tar.bz2) ..."
  mkdir -p "$TTS_PARENT"
  tmp_tar="$(mktemp -t stype-melo-tts.XXXXXX.tar.bz2)"
  trap 'rm -f "$tmp_tar"' EXIT
  curl -fL --retry 3 -o "$tmp_tar" "$TTS_URL"
  rm -rf "$TTS_DIR" "$TTS_PARENT/vits-melo-tts-zh_en"
  tar -xjf "$tmp_tar" -C "$TTS_PARENT"
  mv "$TTS_PARENT/vits-melo-tts-zh_en" "$TTS_DIR"
  echo "✓ MeloTTS 本地模型解压就绪: $TTS_DIR"
else
  echo "⚠ 未检测到完整 MeloTTS 模型 ($TTS_MODEL)；开发运行将自动降级系统音色，正式发版前可执行 ./scripts/ensure-native-deps.sh --download" >&2
  if [ "${REQUIRE_TTS_MODEL:-0}" = "1" ]; then
    missing=1
  fi
fi

if [ "$missing" -ne 0 ]; then
  exit 1
fi
