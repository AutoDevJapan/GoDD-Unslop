use godd_unslop::rewrite::{prepare, run};
use pulldown_cmark::{Event, Parser, Tag, html};
use serde_json::{Value, json};

const COMPARISON: &str = concat!(
    "集計結果の共有方法を決めたいです。今は数字が必要になるたびに担当者に聞いています。",
    "A案はメールにCSVを添付します。すぐに始められますが、更新のたびに手動で送ります。",
    "B案は共有フォルダーにCSVを置きます。各自で見られますが、閲覧権限の管理が必要です。",
    "C案はダッシュボードで公開します。期間を絞り込めますが、開発に2週間かかります。",
    "来週から使いたいので、僕はB案がよいと思います。B案で進めてもいいですか？",
);

#[test]
fn rewrite_uses_the_skills_consultation_guidance() {
    let request: Value = serde_json::from_str(include_str!(
        "../docs/guide-examples/slack-consultation-request.json"
    ))
    .unwrap();
    let prompt = prepare(&request).unwrap();
    let (guidance, payload) = prompt.split_once("\n入力JSON:\n").unwrap();
    let recipient = godd_unslop::skill::recipient_guidance();
    assert!(guidance.contains(&recipient));
    for rule in [
        "親投稿だけで",
        "スレッド返信",
        "相談が必要になった背景",
        "すべての案",
        "長所・短所",
        "その理由",
        "答えてほしい",
        "短い連絡",
        "分け方の指定がない相談",
        "元の投稿の形を保つ",
        "例文は構成の参考",
    ] {
        assert!(
            recipient.contains(rule),
            "missing consultation guidance: {rule}"
        );
    }
    assert!(!guidance.contains("通知の再試行設定"));
    assert_eq!(serde_json::from_str::<Value>(payload).unwrap(), request);
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn slack_thread_keeps_the_tradeoffs_for_every_option_and_the_question() {
    let request = json!({
        "text": COMPARISON,
        "context": {
            "channel": "chat",
            "situation": "Slackに載せる。親投稿とスレッド返信に分ける。"
        }
    });
    let result = run(&request).unwrap();
    let text = result["rewritten_text"]
        .as_str()
        .unwrap()
        .replace("\r\n", "\n");
    let (parent, reply) = text.split_once("\n## スレッド返信\n").expect(&text);
    assert!(parent.starts_with("## 親投稿\n"), "{text}");
    assert!(parent.contains("集計結果"), "{text}");
    assert!(parent.contains("共有"), "{text}");
    assert!(
        !["A案", "B案", "C案", "来週"]
            .iter()
            .any(|option| parent.contains(option)),
        "{text}"
    );
    assert!(!text.lines().any(|line| line.ends_with('\\')), "{text}");
    let (_, body) = parent.split_once('\n').unwrap();
    assert!(!body.trim().contains("\n\n"), "{parent}");
    let list = Parser::new(reply)
        .into_offset_iter()
        .find_map(|(event, range)| matches!(event, Event::Start(Tag::List(_))).then_some(range))
        .expect(&text);
    let background = &reply[..list.start];
    let comparison = &reply[list.clone()];
    let decision = &reply[list.end..];
    let (_, comparison) = comparison.split_once("A案").expect(&text);
    let (a, comparison) = comparison.split_once("B案").expect(&text);
    let (b, c) = comparison.split_once("C案").expect(&text);
    assert!(
        background.contains("担当者") && background.ends_with("\n\n"),
        "{reply}"
    );
    for (option, details) in [
        (a, ["メール", "すぐ", "手動"]),
        (b, ["共有フォルダ", "各自", "閲覧権限"]),
        (c, ["ダッシュボード", "期間", "2週間"]),
    ] {
        for detail in details {
            assert!(option.contains(detail), "missing {detail}: {option}");
        }
    }
    assert!(
        decision.contains("B案") && decision.contains("来週"),
        "{reply}"
    );
    assert!(decision.contains(['？', '?']), "{reply}");

    let mut rendered = String::new();
    html::push_html(&mut rendered, Parser::new(&text));
    assert!(
        rendered.contains("<h2>親投稿</h2>") && rendered.contains("<h2>スレッド返信</h2>"),
        "{rendered}"
    );
    assert!(rendered.matches("<li>").count() >= 3, "{rendered}");
    eprintln!("{text}");
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn short_slack_message_and_ordinary_rewrite_keep_their_post_shape() {
    let short = json!({
        "text": "集計結果は明日の朝までに共有します。",
        "context": {"channel": "chat", "situation": "Slackで同僚に知らせる。"}
    });
    for request in [short, json!({"text": COMPARISON})] {
        let result = run(&request).unwrap();
        let text = result["rewritten_text"].as_str().unwrap();
        assert!(
            !text.contains("親投稿") && !text.contains("スレッド"),
            "{text}"
        );
        if request.get("context").is_some() {
            assert_eq!(text.trim().lines().count(), 1, "{text}");
            assert!(text.contains("明日") && text.contains("朝"), "{text}");
        } else {
            assert!(
                ["A案", "B案", "C案"]
                    .iter()
                    .all(|option| text.contains(option)),
                "{text}"
            );
            assert!(text.contains(['？', '?']), "{text}");
        }
    }
}
