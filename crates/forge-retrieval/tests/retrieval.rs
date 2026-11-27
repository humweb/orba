use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use forge_ai::{Agent, AgentEvent, ChatMessage, ChatModel, Embedder, Event, EventStream, Finish, Part, Request, Role, StopReason, ToolCall, WordEmbedder};
use forge_data::Database;
use forge_retrieval::{Chunking, Index, chunk_text};
use futures::StreamExt as _;
use futures::executor::block_on;

fn small(max_chars: usize, overlap: usize) -> Chunking {
    Chunking { max_chars, overlap }
}

#[test]
fn short_text_is_one_passage_and_paragraphs_are_kept_together_while_they_fit() {
    assert_eq!(chunk_text("Just one line.", Chunking::default()), ["Just one line."]);
    assert!(chunk_text("  \n\n \n", Chunking::default()).is_empty());

    let text = "First paragraph.\n\nSecond paragraph.\n\nThird paragraph is here.";
    let passages = chunk_text(text, small(40, 0));
    assert_eq!(passages, ["First paragraph.\n\nSecond paragraph.", "Third paragraph is here."]);
}

#[test]
fn every_passage_fits_and_nothing_is_lost_even_with_long_paragraphs_and_words() {
    let long_word = "x".repeat(130);
    let text = format!(
        "{}\n\n{long_word}\n\nCaf\u{e9} \u{1F980} na\u{ef}ve r\u{e9}sum\u{e9} {}",
        "The quick brown fox jumps over the lazy dog. ".repeat(12),
        "\u{e9}t\u{e9} ".repeat(40),
    );
    for max in [50, 64, 200] {
        let passages = chunk_text(&text, small(max, 0));
        assert!(passages.iter().all(|passage| passage.chars().count() <= max && !passage.trim().is_empty()), "max {max}");
        // Without overlap the passages are exactly the text, cut up.
        let squash = |text: &str| text.split_whitespace().collect::<String>();
        assert_eq!(squash(&passages.concat()), squash(&text), "max {max}");
    }
}

#[test]
fn overlap_repeats_the_end_of_a_passage_at_the_start_of_the_next() {
    let text = (1..=60).map(|n| format!("word{n}")).collect::<Vec<_>>().join(" ");
    let passages = chunk_text(&text, small(80, 20));
    assert!(passages.len() >= 4);
    for pair in passages.windows(2) {
        let carried = pair[1].split_whitespace().next().unwrap();
        assert!(pair[0].split_whitespace().any(|word| word == carried), "{carried} should repeat from {:?}", pair[0]);
        assert!(pair[1].chars().count() <= 80);
    }
    // Every word is still present, and the last passage is not just a repeat.
    for n in 1..=60 {
        assert!(passages.iter().any(|passage| passage.split_whitespace().any(|word| word == format!("word{n}"))));
    }
    assert!(passages.last().unwrap().contains("word60"));
    let last_two = &passages[passages.len() - 2..];
    assert!(!last_two[0].ends_with(last_two[1].as_str()));
}

fn index() -> Index {
    Index::new(Database::open_in_memory().unwrap(), Arc::new(WordEmbedder::default()), "handbook").unwrap()
}

const LEAVE: &str = "Annual leave\n\nEvery employee gets 25 days of annual leave. Unused leave carries over for one year.";
const EXPENSES: &str = "Expenses\n\nSubmit travel expenses within 30 days. Receipts are required for anything over 20 euros.";
const SECURITY: &str = "Security\n\nReset your password every 90 days. Report a lost laptop to the security desk at once.";

fn handbook() -> Index {
    let index = index();
    for (source, text) in [("leave.md", LEAVE), ("expenses.md", EXPENSES), ("security.md", SECURITY)] {
        assert_eq!(block_on(index.add_text(source, text)).unwrap(), 1);
    }
    index
}

#[test]
fn search_finds_the_document_that_answers_the_question() {
    let index = handbook();
    let top = |query: &str| block_on(index.search(query, 1)).unwrap().remove(0).source;

    assert_eq!(top("How many days of annual leave do I get?"), "leave.md");
    assert_eq!(top("I lost my laptop, who do I report it to?"), "security.md");
    assert_eq!(top("Do I need receipts for travel expenses?"), "expenses.md");
    let all = block_on(index.search("leave", 10)).unwrap();
    assert_eq!(all.len(), 3);
    assert!(all[0].score > all[2].score);
}

#[test]
fn adding_a_document_again_replaces_it_and_documents_can_be_removed() {
    let index = handbook();
    block_on(index.add_text("leave.md", "Annual leave\n\nEvery employee now gets 30 days of annual leave.")).unwrap();

    let hit = block_on(index.search("annual leave days", 1)).unwrap().remove(0);
    assert!(hit.text.contains("30 days") && !hit.text.contains("25 days"), "{}", hit.text);
    assert_eq!(index.sources().unwrap().len(), 3);

    assert!(index.remove("leave.md").unwrap());
    assert!(!index.remove("leave.md").unwrap());
    assert!(block_on(index.search("annual leave days", 10)).unwrap().iter().all(|hit| hit.source != "leave.md"));
}

#[test]
fn long_documents_are_stored_as_several_passages_and_files_are_read_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manual.md");
    let filler = "This section is about nothing in particular and goes on for a while. ".repeat(30);
    std::fs::write(&path, format!("{filler}\n\nThe emergency shutdown code is 4471.\n\n{filler}")).unwrap();
    let index = index().chunking(small(400, 50));

    let passages = block_on(index.add_file(&path)).unwrap();
    assert!(passages > 5, "{passages}");
    let hit = block_on(index.search("What is the emergency shutdown code?", 1)).unwrap().remove(0);
    assert!(hit.text.contains("4471"), "{}", hit.text);
    assert_eq!(hit.source, path.to_string_lossy());
    // Only the passage, not the whole document, goes to the model.
    assert!(hit.text.chars().count() <= 400);

    let binary = dir.path().join("photo.bin");
    std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
    assert!(block_on(index.add_file(&binary)).unwrap_err().to_string().contains("is not a text file"));
}

/// Counts how many texts it was asked to embed, to show what is sent out.
struct Counting {
    name: &'static str,
    texts: Arc<AtomicUsize>,
}

impl Embedder for Counting {
    fn name(&self) -> String {
        self.name.into()
    }

    fn embed(&self, texts: Vec<String>) -> futures::future::BoxFuture<'static, anyhow::Result<Vec<Vec<f32>>>> {
        self.texts.fetch_add(texts.len(), Ordering::SeqCst);
        WordEmbedder::default().embed(texts)
    }
}

#[test]
fn a_collection_built_with_one_embedder_refuses_another() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("docs.db");
    let texts = Arc::new(AtomicUsize::new(0));
    let open = |name: &'static str| {
        let embedder = Arc::new(Counting { name, texts: texts.clone() });
        Index::new(Database::open(&path).unwrap(), embedder, "handbook").unwrap()
    };

    block_on(open("model-a").add_text("leave.md", LEAVE)).unwrap();
    // The same embedder after a restart carries on, embedding only the question.
    assert_eq!(block_on(open("model-a").search("annual leave", 1)).unwrap().len(), 1);
    assert_eq!(texts.load(Ordering::SeqCst), 2);

    let other = open("model-b");
    let error = block_on(other.search("annual leave", 1)).unwrap_err().to_string();
    assert!(error.contains("built with the embedder `model-a`") && error.contains("model-b"), "{error}");
    assert!(block_on(other.add_text("new.md", "text")).is_err());
    // Nothing was sent to the wrong embedder.
    assert_eq!(texts.load(Ordering::SeqCst), 2);
    // Clearing the collection makes it usable again.
    other.remove("leave.md").unwrap();
    assert_eq!(block_on(other.add_text("leave.md", LEAVE)).unwrap(), 1);
}

/// Calls `search_documents` with a fixed query, then answers.
struct Asker {
    turns: std::sync::Mutex<usize>,
    results: Arc<std::sync::Mutex<Vec<String>>>,
}

impl ChatModel for Asker {
    fn name(&self) -> String {
        "asker".into()
    }

    fn stream(&self, request: Request) -> EventStream {
        let mut turns = self.turns.lock().unwrap();
        *turns += 1;
        let message = if *turns == 1 {
            assert_eq!(request.tools[0].name, "search_documents");
            let call = ToolCall {
                id: "t1".into(),
                name: "search_documents".into(),
                input: serde_json::json!({"query": "how many days of annual leave"}),
                malformed_input: None,
            };
            Finish { message: ChatMessage { role: Role::Assistant, parts: vec![Part::ToolCall(call)] }, stop: StopReason::ToolUse }
        } else {
            for part in &request.messages.last().unwrap().parts {
                if let Part::ToolResult(result) = part {
                    self.results.lock().unwrap().push(result.output.clone());
                }
            }
            Finish { message: ChatMessage::assistant("You get 25 days."), stop: StopReason::EndTurn }
        };
        futures::stream::iter([Ok(Event::Finished(message))]).boxed()
    }
}

#[test]
fn a_model_can_search_the_index_through_its_tool() {
    let results = Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = Asker { turns: Default::default(), results: results.clone() };
    let agent = Agent::new(Arc::new(model)).tool(handbook().tool());

    let events: Vec<_> = block_on(agent.run(vec![ChatMessage::user("How much leave do I get?")]).collect());

    assert!(matches!(events.last(), Some(Ok(AgentEvent::Done { .. }))), "{events:?}");
    let results = results.lock().unwrap();
    // The closest passage comes first, labelled with where it is from.
    assert!(results[0].starts_with("<passage source=\"leave.md\">\nAnnual leave"), "{}", results[0]);
    assert!(results[0].contains("25 days of annual leave"));

    // An empty index says so rather than returning nothing.
    let empty = index().tool();
    let model = Asker { turns: Default::default(), results: Arc::new(Default::default()) };
    let seen = model.results.clone();
    block_on(Agent::new(Arc::new(model)).tool(empty).run(vec![ChatMessage::user("hi")]).collect::<Vec<_>>());
    assert_eq!(*seen.lock().unwrap(), ["No documents matched."]);
}
