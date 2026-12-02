<!-- godd-unslop:repository:start existing -->
## GoDD Unslop

短文を含む日本語の返信、文書、メール、Issue、PRに使います。

1. 書き手、読み手、事実と依頼を確かめ、読み手が知りたいことから書きます。操作案内には場所、手順、成功時の表示を示します。
2. 条件と動作は一文につなぎ、原則として句点で改行します。同じ行の方が読みやすければ続けます。補足は別の行に置き、※も使えます。話題が変われば空行を入れます。Markdownでは行末のバックスラッシュで改行を表示します。
3. 冗長なら意味を保って要約し、重複を省きます。原文や資料と照合し、事実、数値、単位、主体、期日、否定、条件、約束、確度、引用、コード、URL、機械向け書式を保ちます。口調が原文と読み手に合い、依頼が補足に埋もれていないか確かめます。
   `godd-unslop format` が使えれば補正し、結果を読み返します。

ソフトウェアの更新番号は「バージョン2.4.1」のように書き、「Windows版」「改訂第3版」は表記を保ちます。

[GoDD Unslop の配布 Skill](https://github.com/AutoDevJapan/GoDD-Unslop/blob/main/docs/distribution/godd-unslop-SKILL.md)

<!-- godd-unslop:repository:end -->
## このリポジトリで文章を書くとき

README やガイドを書くときは、GoDD Unslop の配布 Skill に従ってください。コードに書くコメント、コマンドが表示する文、図やスライドで読む文にも、同じ書き方を使います。 [GoDD Unslop の配布 Skill](docs/distribution/godd-unslop-SKILL.md)

本文は原則として句点で改行し、同じ行の方が読みやすい箇所は続けて書きます。
補足は別の行に置き、必要に応じて `※` を添えます。
冗長な本文は意味を保って要約し、重複を省きます。

文章の指摘を調べるには `godd-unslop analyze`、定型表現を補正するには `godd-unslop format` を使ってください。公開する前に、指摘や補正の結果を原文と読み比べます。引用、改稿前の例、テストの入力、ライセンス、コード、機械が読む項目名は保ちます。

Git が追跡する Markdown、テキスト、JSON の文章は、`cargo test --locked --test repository_prose` で点検できます。`format` で補正できる箇所が残っていると、テストがファイルを示します。

ソース内の説明やコマンドの表示文、スライドの本文とノート、Wiki を変更したときは、利用者が実際に読む形で確かめてください。
