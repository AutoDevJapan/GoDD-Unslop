# GoDD Unslop

日本語のメール、案内文、質問への回答を点検し、読み手に合わせて書き直すツールです。

> 今月の領収書は既定のフォルダーに保存してください。

この文で引っかかるのは「既定」です。\
保存先が「経費」フォルダーなら、その名前を書けば伝わります。

冒頭の引用文を UTF-8 の `article.txt` に保存してください。\
ファイルを保存したフォルダーで端末を開き、次のコマンドを実行します。

```sh
godd-unslop analyze article.txt
```

端末に結果が JSON で表示されます。`findings` に「既定」の位置と指摘の理由が出ます。\
`analyze` は原稿を外部に送りません。

[インストールと使い方（公式Wiki）](https://github.com/AutoDevJapan/GoDD-Unslop/wiki) · [長文のビフォー・アフター](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/%E9%95%B7%E6%96%87%E3%81%AE%E6%94%B9%E7%A8%BF%E4%BE%8B)

`godd-unslop format` は、定型の言い回しを端末内で補正します。通常の返信や Bot の送信へ組み込むには、アプリが補正後の本文を使うように設定します。 [自動補正の導入と動作確認](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/%E8%BF%94%E4%BF%A1%E3%81%A8%E9%80%81%E4%BF%A1%E3%82%92%E8%87%AA%E5%8B%95%E8%A3%9C%E6%AD%A3%E3%81%99%E3%82%8B)

元の質問に合わせて余分な説明を省くときは、`godd-unslop rewrite` に質問と回答を渡します。 [回答の改稿を試す](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/%E5%8E%9F%E7%A8%BF%E3%82%92%E6%9B%B8%E3%81%8D%E7%9B%B4%E3%81%99#質問への回答を書き直す)

リポジトリに導入するときや、原稿がどこへ送られるかを調べたいときは、チーム向けのガイドを開いてください。 [チームで使う](https://github.com/AutoDevJapan/GoDD-Unslop/wiki/%E3%83%81%E3%83%BC%E3%83%A0%E3%81%A7%E4%BD%BF%E3%81%86)

## ライセンス

[GPLv3以降](LICENSE)
