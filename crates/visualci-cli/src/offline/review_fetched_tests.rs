//! The fork question: what it asks, and what it says when the person can't answer or answers no. And which images a
//! fetched run may bring.

use super::{ask, fits};

fn asked(documents: usize, terminal: bool, input: &str) -> (Result<(), String>, String) {
    let mut question = Vec::new();
    let result = ask(documents, terminal, &mut input.as_bytes(), &mut question).map_err(|e| e.to_string());
    (result, String::from_utf8(question).unwrap())
}

#[test]
fn the_question_counts_documents_in_words_that_agree() {
    let (result, question) = asked(1, true, "y\n");
    assert!(result.is_ok());
    assert_eq!(question, "This run may be from a fork's pull request. Draw its 1 new document on this machine? [y/N] ");
    let (_, question) = asked(3, true, "yes\n");
    assert!(question.contains("Draw its 3 new documents on this machine?"), "{question}");
}

#[test]
fn a_no_says_so_and_doesnt_send_the_person_back_to_the_question() {
    for input in ["n\n", "\n", ""] {
        let (result, _) = asked(1, true, input);
        let error = result.unwrap_err();
        assert_eq!(error, "you answered no, so the run's 1 new document wasn't drawn and there's nothing to review");
    }
}

#[test]
fn without_a_terminal_it_refuses_and_says_who_decides() {
    let (result, question) = asked(1, false, "y\n");
    let error = result.unwrap_err();
    assert!(question.is_empty(), "asked without a terminal: {question}");
    assert!(error.contains("its 1 new document wasn't drawn here: anyone may have made it."), "{error}");
    let (result, _) = asked(2, false, "");
    assert!(result.unwrap_err().contains("its 2 new documents weren't drawn here: anyone may have made them."));
}

#[test]
fn a_phone_screenshot_taller_than_jpeg_allows_is_taken_and_a_too_wide_image_isnt() {
    let png = |w, h| {
        let mut out = Vec::new();
        let img = image::GrayImage::new(w, h);
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    };
    assert!(fits("home", &png(375, 71_067)).is_ok());
    let wide = fits("home", &png(65_536, 1)).unwrap_err().to_string();
    assert_eq!(wide, "home: its new image is 65536×1, larger than a fetched image may be");
}
