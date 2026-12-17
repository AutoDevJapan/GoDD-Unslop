# 例文と入力ファイル

<a name="操作を試すサンプル"></a>

領収書の保存先を伝える例を端末で試す手順は、公式 Wiki にあります。 [Wiki「スライドとサンプル」](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/スライドとサンプル)\
原文と、書き手が保存先を確かめて直した文を読み比べられます。 [原文（article.txt）](article.txt) · [改稿例（revised.txt）](revised.txt)

[answer-request.json](answer-request.json) には、元の質問と架空の天気予報が入っています。\
ChatGPT のサブスクリプションでログイン済みの Codex CLI を用意してください。`rewrite` は質問と回答を Codex CLI 経由で ChatGPT に送ります。 [準備とログインの確認](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/原稿を書き直す#codex-cliで文章を書き直す)

サンプルを置いたフォルダーで実行してください。

```sh
godd-unslop rewrite answer-request.json
```

`rewritten_text` を元の回答と比べます。晴れ、最高15℃、最低7℃、降水確率10%が残り、傘を持つ目安の40%が省かれたことを確かめてください。 [改稿の出力の読み方](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/原稿を書き直す#返ってきた本文を読む) · [長文の改稿前後](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/長文の改稿例#東京都の天気を尋ねた例)

`text` の値だけを `godd-unslop format -` の標準入力に渡すと、端末内で定型表現を補正します。傘の目安まで含めて、入力と同じ本文が返ります。

資料の送付を同僚に頼む例では、相手の設定と依頼文を使います。 [相手の設定（recipient.json）](recipient.json) · [依頼文（recipient-request.json）](recipient-request.json)

練習用データベースはリポジトリの外に置きます。ファイルの絶対パスを `GODD_UNSLOP_DB` に指定したら、Wiki の手順に沿って架空の同僚を登録してください。 [練習用データベースを用意する手順](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/相手に合わせて書く#相手の設定を保存する)

## 試作の見積もりをチームに伝える

[受付リーダーの見積もり例](estimate.md) は、作業もチケット番号も架空です。\
Mermaid の図と Markdown の表を表示できる投稿先で試してください。

1. 例をコピーし、冒頭に試作する機能と作業が増える条件を書きます。図の箱には工程とチケット番号、矢印には渡すものを書きます。表には条件ごとの作業をまとめます。
2. プレビューで作業順を追います。例では、検証担当が試作とサンプルの両方を受け取ってから、実機で確認します。
3. 通常の幅と狭い幅で、図の「実装・テスト」と表の「条件」「形式」「機種」がそれぞれ1行に収まるか確かめます。表の「画像も扱うなら」は同じセルの行頭から始まります。保存後も開き直して同じ箇所を見ます。

図を変えるときは、自分で編集してから `rewrite` に本文と表の改稿を頼みます。\
次の例では PowerShell 7 で原稿全体を JSON に変換し、Codex CLI 経由で ChatGPT に送ります。\
サンプルのあるフォルダーで実行し、`rewritten_text` と元の原稿を比べてください。\
図が1つだけでコードが変わっていないこと、表に「形式」と「機種」の両方が残り、機種ごとに全形式を試すと読み取れることを確かめます。

```powershell
@{ text = Get-Content -Raw -Encoding utf8 estimate.md } | ConvertTo-Json | godd-unslop rewrite -
```
