<!-- godd-unslop:repository:start existing -->
## GoDD Unslop

このリポジトリで日本語の返信、文書、メール、Issue、PRなどを書くときは、長さにかかわらず次の手順を使ってください。

1. 書き手と読み手を確かめ、伝える事実や依頼を整理します。読み手が最初に知りたいことから書きます。
   操作を案内するときは、どこで何をするか、何が表示されれば成功かを書きます。
2. どの条件で何をするかが、一文で分かるように書きます。補足は行を分け、話題が変わるときは空行を入れます。
   Markdownで補足を次の行に表示したいときは、その前の行の末尾にバックスラッシュを置きます。
3. 出力前に原文や資料と読み比べ、数値、単位、期日、主体、否定、条件、約束と確かさを保ちます。
   引用、コード、URL、機械が読む形式はそのまま残します。原文と読み手に合う口調か、依頼が補足に埋もれていないかを確かめます。
   `godd-unslop format` を使える環境では、完成した本文を渡し、結果を読み返してから使います。

ソフトウェアの更新番号は「バージョン2.4.1」のように書きます。「Windows版」「改訂第3版」は表記を保ちます。

言い回しや文体の例は、配布 Skill を参照してください。 [GoDD Unslop の Skill](https://github.com/AutoDevJapan/GoDD-Unslop/blob/main/docs/distribution/godd-unslop-SKILL.md)

<!-- godd-unslop:repository:end -->
## このリポジトリで文章を書くとき

README やガイドを書くときは、GoDD Unslop の配布 Skill に従ってください。コードに書くコメント、コマンドが表示する文、図やスライドで読む文にも、同じ書き方を使います。 [GoDD Unslop の配布 Skill](docs/distribution/godd-unslop-SKILL.md)

文章の指摘を調べるには `godd-unslop analyze`、定型表現を補正するには `godd-unslop format` を使ってください。公開する前に、指摘や補正の結果を原文と読み比べます。引用、改稿前の例、テストの入力、ライセンス、コード、機械が読む項目名は保ちます。

Git が追跡する Markdown、テキスト、JSON の文章は、`cargo test --locked --test repository_prose` で点検できます。`format` で補正できる箇所が残っていると、テストがファイルを示します。

ソース内の説明やコマンドの表示文、スライドの本文とノート、Wiki を変更したときは、利用者が実際に読む形で確かめてください。
