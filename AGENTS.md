<!-- godd-unslop:repository:start existing -->
## GoDD Unslop

このリポジトリで日本語の返信、文書、メール、Issue、PRなどを書くときは、短い文章にも次の手順を適用してください。

1. 書き手と読み手、伝える事実や依頼を確認し、読み手が最初に知りたいことから書きます。   操作を案内するときは、どこで何をするか、何が表示されれば成功かを書きます。
2. 条件と動作は一緒に書きます。補足に移るときは行を分け、話題が変わるところには空行を入れます。   Markdownで次の行に見せるときは、行末にバックスラッシュを置きます。
3. 出力前に原文や資料と読み比べます。数値、単位、期日、主体、否定、条件、約束と確かさを保ち、   引用、コード、URLや機械が読む形式は変えません。原文と読み手に合う口調か、依頼が補足に埋もれていないかを確かめます。

ソフトウェアの更新番号は「バージョン2.4.1」のように書きます。「Windows版」「改訂第3版」は表記を保ちます。

言い回しや文体の詳しい例は GoDD Unslop の配布 Skill にあります。 [GoDD Unslop の Skill](https://github.com/AutoDevJapan/GoDD-Unslop/blob/main/docs/distribution/godd-unslop-SKILL.md)

<!-- godd-unslop:repository:end -->
## このリポジトリで文章を書くとき

README やガイドを書くときは、GoDD Unslop の配布 Skill に従ってください。コードに書くコメント、コマンドが表示する文、図やスライドで読む文にも、同じ書き方を使います。 [GoDD Unslop の配布 Skill](docs/distribution/godd-unslop-SKILL.md)

公開する文章は `godd-unslop analyze` の指摘を原文と照らし合わせ、`format` で補正した箇所も読み返してください。引用、改稿前の例、テストの入力、ライセンス、コード、機械が読む項目名は、それぞれの用途に合う形で保ちます。

Git が追跡する Markdown、テキスト、JSON の文章は、`cargo test --locked --test repository_prose` で点検できます。`format` で補正できる箇所が残っていると、テストがファイルを示します。

ソース内の説明やコマンドの表示文、スライドの本文とノート、Wiki を変更したときは、利用者が実際に読む形で確かめてください。
