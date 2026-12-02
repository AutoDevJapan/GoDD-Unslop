<!-- godd-unslop:repository:start existing -->
## GoDD Unslop

このリポジトリで日本語の返信、文書、メール、Issue、PRなどを書くときは、短い文章にも次の手順を使ってください。

1. 書き手と読み手、伝える事実や依頼を確かめます。読み手が最初に知りたいことから書き、操作を案内するときは、場所、手順、成功時の表示を示します。
2. 条件と動作は一文につなぎます。補足は改行し、話題が移るときは空行を入れます。Markdownで補足を次の行に表示するには、行末にバックスラッシュを置きます。
3. 出力前に原文や資料と読み比べます。事実、数値、単位、主体、期日、否定、条件、約束と確かさ、引用、コード、URL、機械が読む書式を保ちます。原文と読み手に口調が合うか、依頼が補足に埋もれていないか確かめます。
   `godd-unslop format` が使える場合は、本文を補正し、結果を読み返してください。

ソフトウェアの更新番号は「バージョン2.4.1」のように書きます。「Windows版」「改訂第3版」は表記を保ちます。

[GoDD Unslop の配布 Skill](https://github.com/AutoDevJapan/GoDD-Unslop/blob/main/docs/distribution/godd-unslop-SKILL.md)に詳しい例があります。

<!-- godd-unslop:repository:end -->
## このリポジトリで文章を書くとき

README やガイドを書くときは、GoDD Unslop の配布 Skill に従ってください。コードに書くコメント、コマンドが表示する文、図やスライドで読む文にも、同じ書き方を使います。 [GoDD Unslop の配布 Skill](docs/distribution/godd-unslop-SKILL.md)

文章の指摘を調べるには `godd-unslop analyze`、定型表現を補正するには `godd-unslop format` を使ってください。公開する前に、指摘や補正の結果を原文と読み比べます。引用、改稿前の例、テストの入力、ライセンス、コード、機械が読む項目名は保ちます。

Git が追跡する Markdown、テキスト、JSON の文章は、`cargo test --locked --test repository_prose` で点検できます。`format` で補正できる箇所が残っていると、テストがファイルを示します。

ソース内の説明やコマンドの表示文、スライドの本文とノート、Wiki を変更したときは、利用者が実際に読む形で確かめてください。
