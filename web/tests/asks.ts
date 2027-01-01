import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import ts from 'typescript';

/** One place in the source where the app asks somebody for something. words: the first English words of its title or label; empty when they are made elsewhere. */
export interface Ask { file: string; kind: string; words: string }
const TICKS = ['Check', 'Agree', 'input'], DIALOGS = ['Dialog', 'Confirm', 'StepUp'];
type Head = ts.JsxOpeningElement | ts.JsxSelfClosingElement;
function one(file: string, n: Head): Ask {
  const kind = n.tagName.getText(), at = n.attributes.properties.find((p): p is ts.JsxAttribute => ts.isJsxAttribute(p) && p.name.getText() === (kind === 'Agree' ? 'name' : TICKS.includes(kind) ? 'label' : 'title')); let words = '';
  const first = (x: ts.Node): void => { if (words) return; if (ts.isStringLiteral(x) && /[a-z]{2}/i.test(x.text) && !(ts.isBinaryExpression(x.parent) && x.parent.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken)) words = x.text.trim(); else ts.forEachChild(x, first); };
  if (at) first(at);
  return { file, kind, words };
}
/** Every check box and dialog in the source, found in the syntax tree, so that a new one cannot be forgotten. */
export function asks(src: string): Ask[] {
  const out: Ask[] = [];
  for (const file of readdirSync(src, { recursive: true, encoding: 'utf8' }).filter((f) => f.endsWith('.tsx')).sort()) {
    const tree = ts.createSourceFile(file, readFileSync(join(src, file), 'utf8'), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const visit = (n: ts.Node): void => {
      if (ts.isJsxOpeningElement(n) || ts.isJsxSelfClosingElement(n)) {
        const kind = n.tagName.getText(), type = n.attributes.properties.find((p) => ts.isJsxAttribute(p) && p.name.getText() === 'type');
        if ((TICKS.includes(kind) || DIALOGS.includes(kind)) && (kind !== 'input' || type?.getText().includes('checkbox'))) {
          out.push(one(file, n));
        }
      }
      ts.forEachChild(n, visit);
    };
    visit(tree);
  }
  return out;
}
/** The dialogs in which something can be typed or chosen. */
export function enters(src: string): string[] {
  const out: string[] = [];
  for (const file of readdirSync(src, { recursive: true, encoding: 'utf8' }).filter((f) => f.endsWith('.tsx'))) {
    const tree = ts.createSourceFile(file, readFileSync(join(src, file), 'utf8'), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const visit = (n: ts.Node): void => {
      const head = ts.isJsxElement(n) ? n.openingElement : ts.isJsxSelfClosingElement(n) ? n : null;
      if (head && DIALOGS.includes(head.tagName.getText()) && (head.tagName.getText() === 'StepUp' || /<(TextField|AreaField|SelectField|Check|Agree|Choice|Field|LanguagePicker|input|textarea|select)\b/.test(n.getText()) || head.attributes.properties.some((p) => ts.isJsxAttribute(p) && p.name.getText() === 'reason'))) {
        const a = one(file, head); out.push(a.file + ' | ' + (a.words || '-'));
      }
      ts.forEachChild(n, visit);
    };
    visit(tree);
  }
  return out;
}
