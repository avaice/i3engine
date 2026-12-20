# CLAUDE.md

## 実装
- JavaScript・DOM に関する実装は標準仕様に従い、仕様から外れた独自の挙動を追加しない

## 動作確認
- WPT（`crates/web` で `cargo run --profile fast --example wpt -- <パス>`）は、必要な範囲だけを新版で流す
  - 実装中: 変更に関係するディレクトリだけを `--compare --no-write` で流す。パスは前方一致なので末尾に `/` を付ける
  - コミット前: 影響しうる広い範囲を `--compare --update` で1回だけ、バックグラウンドで流す。デグレがあれば `results.txt` の更新はコミットしない
  - 旧版のビルドと実行は、デグレが出たときに、落ちたテストだけで行う

## コミット
- メッセージは docs/commit-messages.md に従う
