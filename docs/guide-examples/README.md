# 例文と入力ファイル

<a name="操作を試すサンプル"></a>

領収書の保存先を伝える例を端末で試す手順は、公式 Wiki にあります。 [Wiki「スライドとサンプル」](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/スライドとサンプル)\
原文と、書き手が保存先を確かめて直した文を読み比べられます。 [原文（article.txt）](article.txt) · [改稿例（revised.txt）](revised.txt)

[answer-request.json](answer-request.json) には、元の質問と架空の天気予報が入っています。サンプルを置いたフォルダーで実行してください。

```sh
godd-unslop rewrite answer-request.json
```

`rewritten_text` で、天気・気温・降水確率が残り、質問していない傘の目安が省かれたかを確かめます。`rewrite` は質問と回答を Codex CLI 経由で ChatGPT に送ります。 [改稿の準備と出力の読み方](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/%E5%8E%9F%E7%A8%BF%E3%82%92%E6%9B%B8%E3%81%8D%E7%9B%B4%E3%81%99#質問への回答を書き直す) · [長文の改稿前後](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/%E9%95%B7%E6%96%87%E3%81%AE%E6%94%B9%E7%A8%BF%E4%BE%8B#東京都の天気を尋ねた例)

`text` の値だけを `godd-unslop format -` の標準入力に渡すと、端末内で定型表現を補正します。傘の目安まで含めて、入力と同じ本文が返ります。

資料の送付を同僚に頼む例では、相手の設定と依頼文を使います。 [相手の設定（recipient.json）](recipient.json) · [依頼文（recipient-request.json）](recipient-request.json)

練習用データベースはリポジトリの外に置きます。ファイルの絶対パスを `GODD_UNSLOP_DB` に指定したら、Wiki の手順に沿って架空の同僚を登録してください。 [練習用データベースを用意する手順](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/相手に合わせて書く#相手の設定を保存する)
