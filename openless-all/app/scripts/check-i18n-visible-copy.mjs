import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import ts from 'typescript';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const targets = [
  'src/pages/Overview.tsx',
  'src/pages/Settings.tsx',
  'src/pages/Vocab.tsx',
  'src/pages/History.tsx',
  'src/pages/Style.tsx',
];

const allowedCjkLiterals = new Set([
  '全局',
]);

const cjkPattern = /[\u3400-\u9fff\u3040-\u30ff\uac00-\ud7af]/u;
const violations = [];

for (const relativePath of targets) {
  const filePath = path.join(appDir, relativePath);
  const sourceText = readFileSync(filePath, 'utf8');
  const sourceFile = ts.createSourceFile(filePath, sourceText, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);

  visit(sourceFile, sourceFile, relativePath);
}

if (violations.length > 0) {
  console.error('i18n visible-copy guard failed: move user-visible CJK copy into src/i18n/* resources.');
  for (const violation of violations) {
    console.error(`- ${violation.file}:${violation.line}:${violation.column} ${JSON.stringify(violation.text)}`);
  }
  process.exitCode = 1;
} else {
  console.log(`i18n visible-copy guard ok: ${targets.length} files`);
}

function visit(node, sourceFile, relativePath) {
  if (ts.isJsxText(node)) {
    recordIfVisibleCjk(node.getText(sourceFile), node, sourceFile, relativePath);
  } else if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
    recordIfVisibleCjk(node.text, node, sourceFile, relativePath);
  } else if (ts.isTemplateExpression(node)) {
    recordIfVisibleCjk(node.head.text, node.head, sourceFile, relativePath);
    for (const span of node.templateSpans) {
      recordIfVisibleCjk(span.literal.text, span.literal, sourceFile, relativePath);
    }
  }

  ts.forEachChild(node, child => visit(child, sourceFile, relativePath));
}

function recordIfVisibleCjk(text, node, sourceFile, relativePath) {
  const normalized = text.trim();
  if (!normalized || !cjkPattern.test(normalized)) return;
  if (allowedCjkLiterals.has(normalized)) return;
  if (isAllowedNonVisibleCjk(normalized, node, relativePath)) return;

  const { line, character } = sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile));
  violations.push({
    file: relativePath,
    line: line + 1,
    column: character + 1,
    text: normalized,
  });
}

assert.equal(violations.length, 0);

function isAllowedNonVisibleCjk(text, node, relativePath) {
  if (relativePath !== 'src/pages/Settings.tsx') return false;
  if (text !== '凭据被拒' && text !== '超时') return false;
  return isStringArgumentOfIncludes(node);
}

function isStringArgumentOfIncludes(node) {
  const parent = node.parent;
  if (!parent || !ts.isCallExpression(parent)) return false;
  if (!Array.from(parent.arguments).some(argument => argument === node)) return false;
  const expression = parent.expression;
  return ts.isPropertyAccessExpression(expression) && expression.name.text === 'includes';
}
