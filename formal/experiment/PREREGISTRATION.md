# Lean 実験の事前登録（2026-12-04・結果を見る前に書いた）

## 問い
散文の論証を Lean の定理にすると、proptest や既存のテストでは見えないもの（隠れた前提・偽の論証）が出るか。

## 対象
- T1: `snotra-core/src/indexer/keys.rs` `normalize_file_name_key_into` の「偽陰性を出さない」（散文が前提 2 つを名指し済み）
- T2: `snotra-core/src/search/scoring.rs` `skip_name` の「区切りを含む needle は、区切りを含まない名前に当たりえない」（「証明として飛ばせる」）

## モデル化の規則
- 外部の関数（`char::to_lowercase`・`char::is_whitespace`・memchr の `Finder`・nucleo の照合と `Utf32String::from`）は、中身を見せない変数として置く。要る性質はすべて定理の仮定として書く。
- `axiom` と `sorry` を使わない。`#print axioms` が標準の 3 つ（propext・Classical.choice・Quot.sound）以外を出したら失格。

## 測るもの
- C1: 2 つの定理が通るか。
- C2: Lean が要求した仮定のうち、散文が名指していないものの数と中身。
- C3: 各仮定を Rust で確かめられるか（できれば全コードポイントで）。偽の仮定が出たら、製品の挙動で再現するか。
- 費用: Lean の行数と、かかった手間。

## 判定
- 成功: C1 が通り、かつ「散文が名指していない、効く仮定」が 1 つ以上出るか、偽の仮定が見つかる。
- 失敗: Lean が散文の前提をなぞるだけで、新しい情報が出ない（その場合、利点はカーネル検査だけになる）。
