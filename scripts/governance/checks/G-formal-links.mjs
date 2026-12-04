//! G-formal-links — `formal/` の Lean の定理と Rust のつながりを照合する。規則の正本は `formal/CLAUDE.md`。
import { createHash } from "node:crypto";
import { finding, workspaceMembers } from "../lib.mjs";

export const id = "G-formal-links";

/** @param {object} snapshot  @param {object} ctx buildChecks が組む共有母集団（この検査は使わない） */
export function run(snapshot, ctx) {
  return checkFormalLinks(snapshot);
}

// ---------------------------------------------------------------------------
// **守る命題**: この検査が緑 ⇒ 次の 5 つが成り立つ。
//   1. `formal/Snotra/` の `.lean` はすべて `formal/Snotra.lean` が import している（載せ忘れたファイルは
//      組まれず、`CheckAxioms.lean` の母集団からも漏れる）
//   2. 各 `.lean` は `-- 対応:` を 1 行以上持ち、名指した Rust 関数の指紋が今のコードと一致する
//   3. 各 `.lean` は `Premises` で終わる名前の structure を 1 つ以上持ち、その全 field の直前に
//      仮定のラベル（`-- (X) …`）がある。ラベルは `検知器:` か `契約:` を持つ。structure ごとに、仮定が同時に
//      満たせることを示す定理 `<名前の先頭を小文字にしたもの>_satisfiable` がある（`example` は環境に残らず、
//      `CheckAxioms.lean` が `sorry` を見られないので、定理で置く）
//   4. `検知器:` が名指す Rust の関数が workspace member のどこかに在る
//   5. `premise_` で始まる Rust の関数は、どれかのラベルの `検知器:` から名指されている
//
// 受容する残余:
// - 指紋が見るのはコードの**変化**だけである。モデルが最初からコードと食い違っていることは見ない
// - 定理が `Premises` の外に生の仮定を取っていても、この検査は見ない（`formal/CLAUDE.md` が禁じるだけ）
// - 関数の抽出は字句の近似である（コメント・文字列・文字リテラルを飛ばして波括弧を数える）。
//   マクロが波括弧を生成する形などは数えられないが、そのときは赤（抽出の失敗）か指紋の不一致になる
// ---------------------------------------------------------------------------

const LEAN_DIR = "formal/Snotra/";
const LEAN_ROOT = "formal/Snotra.lean";
const CLAUDE_MD = "formal/CLAUDE.md";
/** 仮定のラベルの行（`-- (A) …`）。 */
const LABEL_RE = /^\s*--\s*\([A-Z][0-9]*\)/;
/** `fn <名前>` の宣言。名前を渡さなければ任意の名前を捕まえる。 */
const fnDeclRe = (name = "([A-Za-z_][A-Za-z0-9_]*)") => new RegExp(`\\bfn\\s+${name}\\s*[<(]`, "g");

export function checkFormalLinks(snapshot) {
  const findings = [];
  const leanFiles = snapshot.files.filter((f) => f.startsWith(LEAN_DIR) && f.endsWith(".lean")).sort();
  // ∀ だけでは、formal/ が丸ごと消えたときに空振りする（原則 8）
  if (leanFiles.length === 0) {
    findings.push(finding(LEAN_DIR, 0, "Lean の定理が 1 つも無い（formal/ が消えたなら、この検査も消す）"));
    return findings;
  }

  // 1. import
  const root = snapshot.read(LEAN_ROOT) ?? "";
  const imported = new Set([...root.matchAll(/^import\s+(\S+)\s*$/gm)].map((m) => m[1]));
  for (const f of leanFiles) {
    const mod = f.slice("formal/".length, -".lean".length).replaceAll("/", ".");
    if (!imported.has(mod)) {
      findings.push(finding(LEAN_ROOT, 0, `${f} を import していない（\`import ${mod}\` を足す）`));
    }
  }

  // Rust の母集団: workspace member 配下の .rs。検知器はテストなので、`src/` だけを見る `crateSourceFiles` ではなく
  // crate 直下の `tests/` も含める
  const { members, error } = workspaceMembers(snapshot);
  if (error) findings.push(finding("Cargo.toml", 0, error));
  const rustFiles = snapshot.files.filter((f) => f.endsWith(".rs") && members.some((m) => f.startsWith(`${m}/`)));
  const rustFnNames = new Set();
  const premiseFns = new Map(); // name -> file
  for (const f of rustFiles) {
    // コメントと文字列の中の `fn premise_x(` を数えないよう、コードの区間だけを見る
    for (const m of codeOf(scanRust(snapshot.read(f) ?? "")).matchAll(fnDeclRe())) {
      rustFnNames.add(m[1]);
      if (m[1].startsWith("premise_")) premiseFns.set(m[1], f);
    }
  }

  const namedDetectors = new Set();
  for (const f of leanFiles) {
    const text = snapshot.read(f) ?? "";
    const lines = text.split(/\r?\n/);

    // 2. 対応と指紋
    let links = 0;
    lines.forEach((line, i) => {
      const m = line.match(/^--\s*対応:\s*(\S+)\s+(\S+)\s+(\S+)\s*$/);
      if (m == null) {
        if (/^--\s*対応:/.test(line)) findings.push(finding(f, i + 1, "`-- 対応:` の形が違う（`-- 対応: <パス> <関数名> <指紋>`）"));
        return;
      }
      links++;
      const [, rsPath, fnName, recorded] = m;
      const src = snapshot.read(rsPath);
      if (src == null) {
        findings.push(finding(f, i + 1, `${rsPath} が無い`));
        return;
      }
      const r = rustFnFingerprint(src, fnName);
      if (r.error) {
        findings.push(finding(f, i + 1, `${rsPath} の ${fnName}: ${r.error}`));
      } else if (r.hash !== recorded) {
        findings.push(
          finding(
            f,
            i + 1,
            `指紋が違う: ${rsPath} の ${fnName} が変わった（注記 ${recorded}・現在 ${r.hash}）。` +
              `定理のモデルが新しいコードと合っているかを読み直し、合っていれば注記を ${r.hash} へ直す` +
              `（${CLAUDE_MD}「指紋が赤になったら」）`,
          ),
        );
      }
    });
    if (links === 0) findings.push(finding(f, 0, "`-- 対応:` が 1 行も無い（モデルが写した Rust 関数を名指す）"));

    // 3. Premises の field とラベル
    let structures = 0;
    for (let i = 0; i < lines.length; i++) {
      const sm = lines[i].match(/^structure\s+(\S*Premises)\b/);
      if (sm == null) continue;
      structures++;
      const witness = `${sm[1][0].toLowerCase()}${sm[1].slice(1)}_satisfiable`;
      if (!lines.some((l) => new RegExp(`^theorem\\s+${witness}\\b`).test(l))) {
        findings.push(finding(f, i + 1, `${sm[1]} の仮定が同時に満たせることを示す定理 ${witness} が無い`));
      }
      // 見出しの行（`where` まで）を飛ばし、字下げの無い空でない行が来るまでを本体とする（空行はまたぐ）
      let j = i;
      while (j < lines.length && !/\bwhere\s*$/.test(lines[j])) j++;
      let fields = 0;
      for (j = j + 1; j < lines.length && !/^\S/.test(lines[j]); j++) {
        const fm = lines[j].match(/^\s+([a-z_][A-Za-z0-9_']*)\s*:/);
        if (fm == null) continue;
        fields++;
        const prev = lines[j - 1];
        if (!LABEL_RE.test(prev)) {
          findings.push(finding(f, j + 1, `仮定 ${fm[1]} の直前にラベル（\`-- (X) …\`）が無い`));
        }
      }
      if (fields === 0) findings.push(finding(f, i + 1, "Premises に field が 1 つも無い（読み取りの形が変わった）"));
    }
    if (structures === 0) findings.push(finding(f, 0, "`Premises` で終わる名前の structure が無い"));

    // `example` は環境に残らず、`CheckAxioms.lean` が中の `sorry` を見られない
    lines.forEach((line, i) => {
      if (/^example\b/.test(line)) findings.push(finding(f, i + 1, "`example` を使わない（名前付きの定理にする）"));
    });

    // ラベルの中身と 4. 検知器の在否
    lines.forEach((line, i) => {
      if (!LABEL_RE.test(line)) return;
      const dets = [...line.matchAll(/検知器:\s*`([A-Za-z0-9_]+)`/g)].map((m) => m[1]);
      if (dets.length === 0 && !/契約:/.test(line)) {
        findings.push(finding(f, i + 1, "仮定のラベルに `検知器: `<テスト関数名>`` も `契約:` も無い"));
      }
      for (const d of dets) {
        namedDetectors.add(d);
        if (!rustFnNames.has(d)) findings.push(finding(f, i + 1, `検知器 ${d} が Rust に無い`));
      }
    });
  }

  // 5. premise_ の逆向き
  for (const [name, file] of premiseFns) {
    if (!namedDetectors.has(name)) {
      findings.push(finding(file, 0, `${name} はどの Lean の仮定からも名指されていない（\`premise_\` は formal の検知器の名前である）`));
    }
  }
  return findings;
}

/**
 * Rust のソースから `fn <name>` を 1 つ抜き出し、コメントとコードの区間の空白を除いた字句の指紋（sha256 の先頭 16 桁）を返す。
 * 0 個・2 個以上・本体の波括弧が閉じない形は `{ error }` を返す。
 */
export function rustFnFingerprint(src, name) {
  const segs = scanRust(src);
  const code = codeOf(segs);
  const plain = segs.map((s) => s.text).join("");
  const hits = [...code.matchAll(fnDeclRe(name))];
  if (hits.length === 0) return { error: "関数が見つからない" };
  if (hits.length > 1) return { error: `同名の関数が ${hits.length} 個ある（指紋の対象が決まらない）` };
  const start = hits[0].index;
  const open = code.indexOf("{", start);
  if (open < 0) return { error: "本体の `{` が無い" };
  let depth = 0;
  let end = -1;
  for (let k = open; k < code.length; k++) {
    if (code[k] === "{") depth++;
    else if (code[k] === "}") {
      depth--;
      if (depth === 0) {
        end = k;
        break;
      }
    }
  }
  if (end < 0) return { error: "本体の波括弧が閉じない" };
  // コードの区間の空白はすべて落とす（rustfmt の整形・字下げの変更で赤にしない）。文字列の中身は残す
  let body = "";
  for (let k = start; k <= end; k++) {
    if (code[k] === "\u0000" || !/\s/.test(code[k])) body += plain[k];
  }
  return { hash: createHash("sha256").update(body, "utf8").digest("hex").slice(0, 16) };
}

/** コメントを落としたコードと文字列を元の順でつなぎ、文字列の区間を NUL で塞ぐ（位置は `segs` の連結と揃う）。
 *  文字列の中の `fn` や波括弧を数えないための形である。 */
function codeOf(segs) {
  return segs.map((s) => (s.kind === "code" ? s.text : "\u0000".repeat(s.text.length))).join("");
}

/**
 * Rust のソースを、コード・文字列（文字リテラルを含む）の区間へ分ける。コメントは落とす。
 * 字句の近似であり、構文は解析しない。
 */
export function scanRust(src) {
  const segs = [];
  let buf = "";
  const flush = () => {
    if (buf) segs.push({ kind: "code", text: buf });
    buf = "";
  };
  let i = 0;
  const n = src.length;
  while (i < n) {
    const c = src[i];
    const next = src[i + 1];
    if (c === "/" && next === "/") {
      while (i < n && src[i] !== "\n") i++;
      continue;
    }
    if (c === "/" && next === "*") {
      let depth = 1;
      i += 2;
      while (i < n && depth > 0) {
        if (src[i] === "/" && src[i + 1] === "*") (depth++, (i += 2));
        else if (src[i] === "*" && src[i + 1] === "/") (depth--, (i += 2));
        else i++;
      }
      buf += " ";
      continue;
    }
    const prevIdent = i > 0 && /[A-Za-z0-9_]/.test(src[i - 1]);
    // raw 文字列 r"…" / r#"…"# / br"…"
    const raw = !prevIdent ? src.slice(i).match(/^b?r(#*)"/) : null;
    if (raw) {
      const close = `"${raw[1]}`;
      const endIdx = src.indexOf(close, i + raw[0].length);
      const stop = endIdx < 0 ? n : endIdx + close.length;
      flush();
      segs.push({ kind: "str", text: src.slice(i, stop) });
      i = stop;
      continue;
    }
    if (c === '"') {
      let k = i + 1;
      while (k < n && src[k] !== '"') k += src[k] === "\\" ? 2 : 1;
      flush();
      segs.push({ kind: "str", text: src.slice(i, k + 1) });
      i = k + 1;
      continue;
    }
    if (c === "'") {
      const ch = src.slice(i).match(/^'(?:\\u\{[0-9A-Fa-f]+\}|\\x[0-9A-Fa-f]{2}|\\.|[^\\'\n])'/u);
      if (ch) {
        flush();
        segs.push({ kind: "str", text: ch[0] });
        i += ch[0].length;
        continue;
      }
      // ライフタイム（'a）はコードのまま
    }
    buf += c;
    i++;
  }
  flush();
  return segs;
}
