import { describe, it, expect } from "vitest";
import { snap } from "../test-helpers.mjs";
import { checkFormalLinks, rustFnFingerprint, scanRust } from "./G-formal-links.mjs";

const RS = `fn target(x: &str) -> bool {
    // コメント
    x.contains('{') && x != "}"
}

#[test]
fn premise_target_prop() {}
`;
const HASH = rustFnFingerprint(RS, "target").hash;

const LEAN = (hash = HASH, extra = "") => `/-! doc -/
-- 対応: a/src/lib.rs target ${hash}
namespace X

structure Premises (f : Nat → Nat) : Prop where
  -- (A) 何か。検知器: \`premise_target_prop\`
  a : ∀ n, f n = n
  -- (B) 外部の約束。契約: なにか の API
  b : f 0 = 0

theorem premises_satisfiable : ∃ f, Premises f := ⟨id, ⟨fun _ => rfl, rfl⟩⟩
${extra}
end X
`;

const base = {
  "Cargo.toml": '[workspace]\nmembers = ["a"]\n',
  "a/src/lib.rs": RS,
  "formal/Snotra.lean": "import Snotra.M\n",
  "formal/Snotra/M.lean": LEAN(),
};
const run = (over = {}) => checkFormalLinks(snap({ ...base, ...over }));
const msgs = (over) => run(over).map((x) => x.message);

describe("G-formal-links（formal の定理と Rust のつながり）", () => {
  it("緑: import・指紋・ラベル・検知器の対がそろっている", () => {
    expect(run()).toEqual([]);
  });

  it("赤: formal/Snotra/ に .lean が 1 つも無い（∀ が空振りしないための ∃）", () => {
    const s = { ...base };
    delete s["formal/Snotra/M.lean"];
    expect(checkFormalLinks(snap(s)).map((x) => x.message)).toEqual([
      expect.stringContaining("Lean の定理が 1 つも無い"),
    ]);
  });

  it("赤: Snotra.lean が import していないファイル", () => {
    expect(msgs({ "formal/Snotra.lean": "" })).toEqual([expect.stringContaining("import Snotra.M")]);
  });

  it("赤: Rust 関数の中身が変わると指紋が違う（新しい指紋を名指す）", () => {
    const changed = RS.replace('x != "}"', 'x != "]"');
    const m = msgs({ "a/src/lib.rs": changed });
    expect(m).toHaveLength(1);
    expect(m[0]).toContain("指紋が違う");
    expect(m[0]).toContain(rustFnFingerprint(changed, "target").hash);
  });

  it("緑: コメントと空白だけの変更では指紋は変わらない", () => {
    const cosmetic = RS.replace("// コメント", "// 別のコメント\n    /* ブロック */").replace("x.contains", "x .contains");
    expect(run({ "a/src/lib.rs": cosmetic })).toEqual([]);
  });

  it("赤: 名指した関数が無い・名指したファイルが無い", () => {
    expect(msgs({ "formal/Snotra/M.lean": LEAN().replace("a/src/lib.rs target", "a/src/lib.rs gone") })).toEqual([
      expect.stringContaining("関数が見つからない"),
    ]);
    expect(msgs({ "formal/Snotra/M.lean": LEAN().replace("a/src/lib.rs", "a/src/none.rs") })).toEqual([
      expect.stringContaining("a/src/none.rs が無い"),
    ]);
  });

  it("赤: 同名の関数が 2 つある（指紋の対象が決まらない）", () => {
    expect(msgs({ "a/src/lib.rs": RS + "\nmod m { fn target() {} }\n" })).toEqual([
      expect.stringContaining("同名の関数が 2 個ある"),
    ]);
  });

  it("赤: `-- 対応:` が無い・形が違う", () => {
    expect(msgs({ "formal/Snotra/M.lean": LEAN().replace(/^-- 対応:.*$/m, "") })).toEqual([
      expect.stringContaining("`-- 対応:` が 1 行も無い"),
    ]);
    expect(msgs({ "formal/Snotra/M.lean": LEAN().replace(` ${HASH}`, "") })).toEqual([
      expect.stringContaining("形が違う"),
      expect.stringContaining("1 行も無い"),
    ]);
  });

  it("赤: Premises の field の直前にラベルが無い", () => {
    const lean = LEAN().replace("  -- (B) 外部の約束。契約: なにか の API\n", "");
    expect(msgs({ "formal/Snotra/M.lean": lean })).toEqual([expect.stringContaining("仮定 b の直前にラベル")]);
  });

  it("赤: 空行の後に足した field もラベルを要る（本体の読み取りは空行で止まらない）", () => {
    const lean = LEAN().replace("  b : f 0 = 0\n", "  b : f 0 = 0\n\n  c : f 1 = 1\n");
    expect(msgs({ "formal/Snotra/M.lean": lean })).toEqual([expect.stringContaining("仮定 c の直前にラベル")]);
  });

  it("赤: 仮定が同時に満たせることを示す定理が無く、example で置いた（公理の検査が sorry を見られない）", () => {
    const lean = LEAN().replace("theorem premises_satisfiable", "example");
    expect(msgs({ "formal/Snotra/M.lean": lean })).toEqual([
      expect.stringContaining("premises_satisfiable が無い"),
      expect.stringContaining("`example` を使わない"),
    ]);
  });

  it("赤: ラベルに検知器も契約も無い", () => {
    const lean = LEAN().replace("契約: なにか の API", "説明だけ");
    expect(msgs({ "formal/Snotra/M.lean": lean })).toEqual([expect.stringContaining("検知器")]);
  });

  it("赤: Premises の structure が無い", () => {
    const lean = LEAN().replace("structure Premises", "structure Other");
    expect(msgs({ "formal/Snotra/M.lean": lean })).toEqual([expect.stringContaining("structure が無い")]);
  });

  it("赤: 検知器が Rust に無い／premise_ のテストがどこからも名指されていない（対の両向き）", () => {
    const renamed = RS.replace("premise_target_prop", "premise_other");
    const m = msgs({ "a/src/lib.rs": renamed });
    expect(m).toEqual(
      expect.arrayContaining([
        expect.stringContaining("検知器 premise_target_prop が Rust に無い"),
        expect.stringContaining("premise_other はどの Lean の仮定からも名指されていない"),
      ]),
    );
    expect(m).toHaveLength(2);
  });

  it("不混入: コメントと文字列の中の `fn premise_x(` は数えない", () => {
    expect(run({ "a/src/lib.rs": RS + '\n// fn premise_in_comment() {}\nconst S: &str = "fn premise_in_str() {}";\n' })).toEqual([]);
  });

  it("不混入: workspace member の外の .rs にある premise_ は数えない", () => {
    expect(run({ "scripts/x.rs": "fn premise_elsewhere() {}" })).toEqual([]);
  });
});

describe("rustFnFingerprint / scanRust（字句の近似）", () => {
  it("文字列・文字リテラル・コメントの中の波括弧を数えない", () => {
    const src = "fn f() { let a = \"}\"; let b = '}'; /* } */ // }\n let c = r#\"}\"#; }\nfn g() {}";
    const r = rustFnFingerprint(src, "f");
    expect(r.error).toBeUndefined();
    expect(rustFnFingerprint(src.replace("fn g() {}", "fn g() { 1 }"), "f").hash).toBe(r.hash);
  });
  it("ライフタイムを文字リテラルと取り違えない", () => {
    const src = "fn f<'a>(x: &'a str) -> &'a str { x }";
    expect(rustFnFingerprint(src, "f").error).toBeUndefined();
  });
  it("コメントは落とし、文字列は残す", () => {
    const segs = scanRust('a // x\n"//y" /* z */ b');
    expect(segs.map((s) => s.text).join("")).toBe('a \n"//y"   b');
  });
});
