import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';

const fallbackDyldPaths = [
  '/opt/homebrew/Cellar/openssl@3/3.6.0/lib',
  '/opt/homebrew/Cellar/zstd/1.5.7/lib',
].filter(path => existsSync(path));

const env = {
  ...process.env,
  OPENLESS_HOTKEY_INJECTION_DRY_RUN: '1',
};

if (process.platform === 'darwin' && !env.DYLD_LIBRARY_PATH && fallbackDyldPaths.length > 0) {
  env.DYLD_LIBRARY_PATH = fallbackDyldPaths.join(':');
}

const result = spawnSync(
  'cargo',
  ['test', '--manifest-path', 'src-tauri/Cargo.toml', 'hotkey_injection_gate_logs_pressed_and_cancels', '--', '--nocapture'],
  {
    env,
    encoding: 'utf8',
    timeout: 30_000,
  },
);

const output = `${result.stdout ?? ''}${result.stderr ?? ''}`;
process.stdout.write(result.stdout ?? '');
process.stderr.write(result.stderr ?? '');

if (result.status !== 0) {
  if (result.error) {
    console.error(result.error.message);
  }
  process.exit(result.status ?? 1);
}

if (!output.includes('[coord] hotkey pressed')) {
  console.error("Hotkey injection gate did not emit '[coord] hotkey pressed'.");
  process.exit(1);
}

console.log('Hotkey injection gate passed.');
