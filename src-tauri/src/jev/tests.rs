use std::sync::mpsc;

use super::*;

const NOBODY: Sender = Sender { contact: false, colleague: false };
const CONTACT: Sender = Sender { contact: true, colleague: false };
const COLLEAGUE: Sender = Sender { contact: false, colleague: true };

fn folder(name: &str) -> Folder {
    Folder { name: name.into(), display: name.into(), role: None, depth: 0, selectable: true, unseen: 0, total: 0 }
}

fn answer(label: &str, description: &str, move_to: Option<&str>) -> Answer {
    Answer { label: label.into(), description: description.into(), move_to: move_to.map(str::to_string), ..Default::default() }
}

fn choice() -> Question {
    Question {
        id: "a1b2".into(),
        name: "Cartella".into(),
        enabled: true,
        kind: Kind::Choice,
        instructions: "In quale cartella va questo messaggio?".into(),
        answers: vec![
            answer("Fatture", "fatture e note di credito dei fornitori", Some("Fatture")),
            answer("Clienti", "", Some("Clienti")),
            answer("Altro", "tutto il resto", None),
        ],
        threshold: 0.75,
        contact_threshold: None,
        hold: false,
    }
}

fn noul() -> Question {
    Question {
        id: "c3d4".into(),
        name: "Urgente".into(),
        enabled: true,
        kind: Kind::Noul,
        instructions: "Il mittente chiede una risposta in giornata.".into(),
        answers: vec![
            Answer { label: "Sì".into(), description: "chiede di rispondere oggi".into(), flag: true, ..Default::default() },
            Answer { label: "No".into(), ..Default::default() },
        ],
        threshold: 0.8,
        contact_threshold: None,
        hold: false,
    }
}

fn score() -> Question {
    Question {
        id: "e5f6".into(),
        name: "Priorità".into(),
        enabled: true,
        kind: Kind::Score,
        instructions: "Quanto è importante rispondere presto?".into(),
        answers: vec![answer("Bassa", "", None), answer("Media", "entro la settimana", None), answer("Alta", "", None)],
        threshold: 0.65,
        contact_threshold: None,
        hold: false,
    }
}

#[test]
fn normalize_cleans_and_checks() {
    let folders = [folder("Fatture"), folder("Clienti")];
    let mut q = choice();
    q.id = String::new();
    q.name = "  Cartella ".into();
    q.threshold = 1.7;
    q.answers[2].move_to = Some("INBOX".into());
    let mut n = noul();
    n.answers = vec![Answer { label: "Vero".into(), ..Default::default() }];
    let cfg = normalize(JevConfig { questions: vec![q, n] }, &folders).unwrap();
    let (q, n) = (&cfg.questions[0], &cfg.questions[1]);
    assert_eq!(q.name, "Cartella");
    assert_eq!(q.id.len(), 16, "id nuovo");
    assert_eq!(q.threshold, 0.99);
    assert_eq!(q.answers[2].move_to, None, "Posta in arrivo = resta dov'è");
    assert_eq!(n.answers.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["Sì", "No"]);

    let fails = |f: fn(&mut Question)| {
        let mut q = choice();
        f(&mut q);
        normalize(JevConfig { questions: vec![q] }, &folders).unwrap_err().to_string()
    };
    assert!(fails(|q| q.name = " ".into()).contains("nome"));
    assert!(fails(|q| q.instructions.clear()).contains("domanda"));
    assert!(fails(|q| q.answers.truncate(1)).contains("almeno 2"));
    assert!(fails(|q| q.answers[1].label = "fatture".into()).contains("due volte"));
    assert!(fails(|q| q.answers[1].label.clear()).contains("nome a ogni risposta"));
    assert!(fails(|q| q.answers[0].move_to = Some("Sparita".into())).contains("non c'è più"));
    let mut s = score();
    s.answers = (0..11).map(|i| answer(&format!("Livello {i}"), "", None)).collect();
    assert!(normalize(JevConfig { questions: vec![s] }, &folders).unwrap_err().to_string().contains("al massimo 10"));

    // Due domande con lo stesso id: la seconda ne prende uno nuovo
    let cfg = normalize(JevConfig { questions: vec![noul(), noul()] }, &folders).unwrap();
    assert_ne!(cfg.questions[0].id, cfg.questions[1].id);
}

#[test]
fn request_has_the_criteria_of_each_kind() {
    let v = questions_json(&[choice(), noul(), score()]);
    assert_eq!(v["q_a1b2"]["type"], "choice");
    assert_eq!(v["q_a1b2"]["instructions"], "In quale cartella va questo messaggio?");
    assert_eq!(v["q_a1b2"]["criteria"]["Fatture"], "fatture e note di credito dei fornitori");
    assert_eq!(v["q_a1b2"]["criteria"]["Clienti"], Value::Null);
    assert_eq!(v["q_c3d4"]["type"], "noul");
    assert_eq!(v["q_c3d4"]["criteria"], json!({ "true": "chiede di rispondere oggi", "false": "No" }));
    assert_eq!(v["q_e5f6"]["criteria"], json!(["Bassa", "Media: entro la settimana", "Alta"]));
}

#[test]
fn reads_choice_answers() {
    let q = choice();
    let o = read_outcome(&q, Some(&json!({ "type": "choice", "choice": "Fatture", "confidence": 0.92 })), false);
    assert_eq!((o.answer.as_deref(), o.confidence, o.sure), (Some("Fatture"), Some(0.92), true));
    // Senza confidence: la probabilità della risposta scelta
    let o = read_outcome(
        &q,
        Some(&json!({ "choice": "clienti", "probabilities": { "Fatture": 0.2, "Clienti": 0.7, "Altro": 0.1 } })),
        false,
    );
    assert_eq!((o.answer.as_deref(), o.confidence, o.sure), (Some("Clienti"), Some(0.7), false));
    assert_eq!(o.probabilities[0], Prob { answer: "Clienti".into(), p: 0.7 });
    // Una risposta che non c'è, nessuna risposta
    let o = read_outcome(&q, Some(&json!({ "choice": "Spam" })), false);
    assert!(o.error.unwrap().contains("Spam") && !o.sure);
    assert!(read_outcome(&q, None, false).error.is_some());
}

#[test]
fn reads_yes_no_and_score_answers() {
    let o = read_outcome(&noul(), Some(&json!({ "type": "noul", "noul": 0.15 })), false);
    assert_eq!(o.answer.as_deref(), Some("No"));
    assert!((o.confidence.unwrap() - 0.85).abs() < 1e-9);
    assert!(o.sure, "0,85 ≥ 0,8");
    assert_eq!(o.probabilities[0].answer, "No");
    let o = read_outcome(&noul(), Some(&json!({ "noul": 0.55 })), false);
    assert_eq!((o.answer.as_deref(), o.sure), (Some("Sì"), false));

    let s = score();
    // Probabilità per gradino, scritte come nella richiesta
    let o = read_outcome(
        &s,
        Some(&json!({ "score": 1.2, "probabilities": { "Bassa": 0.1, "Media: entro la settimana": 0.8, "Alta": 0.1 }, "confidence": 0.8 })),
        false,
    );
    assert_eq!((o.answer.as_deref(), o.score, o.sure), (Some("Media"), Some(1.2), true));
    // Probabilità per posizione
    let o = read_outcome(&s, Some(&json!({ "score": 2, "probabilities": { "0": 0.05, "1": 0.25, "2": 0.7 } })), false);
    assert_eq!((o.answer.as_deref(), o.confidence), (Some("Alta"), Some(0.7)));
    // Solo il punteggio: il gradino più vicino, ma senza sicurezza non si agisce
    let o = read_outcome(&s, Some(&json!({ "score": 0.4 })), false);
    assert_eq!((o.answer.as_deref(), o.confidence, o.sure), (Some("Bassa"), None, false));
}

#[test]
fn actions_take_only_sure_answers_first_folder_wins() {
    let mut second = choice();
    second.id = "zz".into();
    second.name = "Seconda".into();
    let qs = [choice(), noul(), second];
    let sure = |q: &Question, a: &str| Outcome {
        question: q.name.clone(),
        answer: Some(a.into()),
        confidence: Some(0.9),
        sure: true,
        ..Default::default()
    };
    let a = actions(&qs, &[sure(&qs[0], "Fatture"), sure(&qs[1], "Sì"), sure(&qs[2], "Clienti")], NOBODY);
    assert_eq!(a.move_to.as_deref(), Some("Fatture"));
    assert!(a.flag && !a.mark_read);
    assert_eq!(a.by, ["Cartella", "Urgente"], "la seconda cartella non vale");

    let mut unsure = sure(&qs[0], "Fatture");
    unsure.sure = false;
    let a = actions(&qs, &[unsure, sure(&qs[1], "No"), sure(&qs[2], "Altro")], NOBODY);
    assert!(a.is_empty() && a.by.is_empty(), "«No» e «Altro» non fanno niente");
}

/// Le domande consigliate: spam più morbido per chi è in rubrica, da fare con
/// scadenza e inizio del titolo presi da altre domande.
fn spam() -> Question {
    let promo = Reaction { move_to: Some("INBOX.Promozioni".into()), ..Default::default() };
    Question {
        id: "spam".into(),
        name: "Spam e pubblicità".into(),
        enabled: true,
        kind: Kind::Choice,
        instructions: "Che tipo di messaggio è?".into(),
        answers: vec![
            Answer { mark_read: true, contacts: Some(promo), ..answer("Spam", "truffe", Some("INBOX.Spam")) },
            Answer { mark_read: true, contacts: Some(Reaction::default()), ..answer("Pubblicità", "promozioni", Some("INBOX.Promozioni")) },
            answer("Posta normale", "", None),
        ],
        threshold: 0.8,
        contact_threshold: Some(0.9),
        hold: false,
    }
}

fn sure_at(q: &Question, a: &str, c: f64) -> Outcome {
    read_outcome(q, Some(&json!({ "choice": a, "confidence": c })), false)
}

#[test]
fn spam_is_softer_for_contacts() {
    let q = spam();
    let qs = std::slice::from_ref(&q);
    // Sconosciuto: in Posta indesiderata, letto
    let a = actions(qs, &[sure_at(&q, "Spam", 0.85)], NOBODY);
    assert_eq!((a.move_to.as_deref(), a.mark_read), (Some("INBOX.Spam"), true));
    // In rubrica serve il 90%: all'85% non si fa niente
    let o = read_outcome(&q, Some(&json!({ "choice": "Spam", "confidence": 0.85 })), true);
    assert!(!o.sure && o.threshold == 0.9);
    // In rubrica e sicuro: Promozioni, da leggere
    let o = read_outcome(&q, Some(&json!({ "choice": "Spam", "confidence": 0.95 })), true);
    let a = actions(qs, &[o], CONTACT);
    assert_eq!((a.move_to.as_deref(), a.mark_read), (Some("INBOX.Promozioni"), false));
    // Pubblicità da chi è in rubrica: resta dov'è
    let o = read_outcome(&q, Some(&json!({ "choice": "Pubblicità", "confidence": 0.95 })), true);
    assert!(actions(qs, &[o], CONTACT).is_empty());
}

#[test]
fn todo_takes_due_and_title_from_other_questions() {
    let todo = Question {
        id: "dafare".into(),
        name: "Da fare".into(),
        enabled: true,
        kind: Kind::Noul,
        instructions: "Mi chiede di fare qualcosa.".into(),
        answers: vec![Answer { label: "Sì".into(), todo: true, ..Default::default() }, Answer { label: "No".into(), ..Default::default() }],
        threshold: 0.75,
        contact_threshold: None,
        hold: false,
    };
    let what = Question {
        id: "cosa".into(),
        name: "Che cosa fare".into(),
        answers: vec![
            Answer { todo_title: "Rispondere".into(), ..answer("Rispondere", "", None) },
            Answer { todo_title: "Pagare".into(), ..answer("Pagare", "", None) },
        ],
        threshold: 0.6,
        ..choice()
    };
    let when = Question {
        id: "quando".into(),
        name: "Entro quando".into(),
        answers: vec![
            Answer { due_days: Some(0), ..answer("Oggi", "", None) },
            Answer { due_days: Some(7), ..answer("Entro la settimana", "", None) },
            answer("Nessuna scadenza", "", None),
        ],
        threshold: 0.6,
        ..choice()
    };
    let qs = [todo.clone(), what.clone(), when.clone()];
    let yes = read_outcome(&todo, Some(&json!({ "noul": 0.9 })), false);
    let a = actions(&qs, &[yes, sure_at(&what, "Rispondere", 0.7), sure_at(&when, "Entro la settimana", 0.8)], NOBODY);
    assert!(a.todo);
    assert_eq!((a.todo_title.as_deref(), a.due_days), (Some("Rispondere"), Some(7)));
    assert_eq!(a.by, ["Da fare", "Che cosa fare", "Entro quando"]);
    // Senza il sì, titolo e scadenza non servono a niente
    let no = read_outcome(&todo, Some(&json!({ "noul": 0.1 })), false);
    let a = actions(&qs, &[no, sure_at(&what, "Pagare", 0.9), sure_at(&when, "Oggi", 0.9)], NOBODY);
    assert!(a.is_empty() && a.due_days.is_none() && a.todo_title.is_none() && a.by.is_empty());
}

#[test]
fn unsure_hold_question_keeps_the_mail_in_inbox() {
    let mut q = spam();
    q.answers[2].move_to = Some("INBOX.Archivio".into());
    q.hold = true;
    let todo = Question { hold: true, ..noul() };
    let qs = [q.clone(), todo.clone()];
    // Tutte e due sicure: esce da Posta in arrivo
    let yes = read_outcome(&todo, Some(&json!({ "noul": 0.95 })), false);
    let a = actions(&qs, &[sure_at(&q, "Posta normale", 0.9), yes.clone()], NOBODY);
    assert_eq!((a.move_to.as_deref(), a.held.len()), (Some("INBOX.Archivio"), 0));
    // Il da fare è incerto: resta in Posta in arrivo, da leggere, ma il contrassegno del sì sicuro vale
    let maybe = read_outcome(&todo, Some(&json!({ "noul": 0.6 })), false);
    let a = actions(&qs, &[sure_at(&q, "Spam", 0.95), maybe], NOBODY);
    assert_eq!((a.move_to.as_deref(), a.mark_read), (None, false));
    assert_eq!(a.held, ["Urgente"]);
    assert!(a.by.is_empty(), "lo spam sicuro non ha fatto niente");
    // Jev non ha risposto alla domanda che trattiene: idem
    let missing = read_outcome(&q, None, false);
    let a = actions(&qs, &[missing, yes], NOBODY);
    assert_eq!((a.move_to.as_deref(), a.flag, a.held.as_slice()), (None, true, ["Spam e pubblicità".to_string()].as_slice()));
    // Senza «trattieni» la domanda incerta non blocca le altre
    let free = [Question { hold: false, ..q.clone() }, Question { hold: false, ..todo.clone() }];
    let maybe = read_outcome(&todo, Some(&json!({ "noul": 0.6 })), false);
    let a = actions(&free, &[sure_at(&q, "Spam", 0.95), maybe], NOBODY);
    assert_eq!((a.move_to.as_deref(), a.mark_read), (Some("INBOX.Spam"), true));
}

#[test]
fn colleague_is_the_same_company_domain() {
    let own = "marco@negozio.example";
    assert!(colleague("sara@negozio.example", own));
    assert!(colleague(" Sara@NEGOZIO.example ", own));
    assert!(colleague(own, own), "la mail mandata a se stessi");
    assert!(!colleague("sara@altro.example", own));
    assert!(!colleague("sara@negozio.example.truffa.example", own));
    assert!(!colleague("senza-chiocciola", own));
    // Con una casella di un servizio per tutti nessuno è un collega
    assert!(!colleague("chiunque@gmail.com", "marco@gmail.com"));
    assert!(!colleague("ufficio@pec.negozio.example", "marco@pec.negozio.example"));
    let rubrica: HashSet<String> = ["fornitore@altro.example".to_string()].into();
    assert_eq!(Sender::new("Fornitore@altro.example", own, &rubrica), CONTACT);
    assert_eq!(Sender::new("sara@negozio.example", own, &rubrica), COLLEAGUE);
    assert!(COLLEAGUE.known() && CONTACT.known() && !NOBODY.known());
}

#[test]
fn colleague_mail_never_leaves_inbox_as_advertising() {
    let mut q = spam();
    q.answers[2].move_to = Some("INBOX.Archivio".into());
    let todo = noul();
    let qs = [q.clone(), todo.clone()];
    let yes = read_outcome(&todo, Some(&json!({ "noul": 0.95 })), true);
    // Una collega manda un volantino da guardare e Jev dice «Pubblicità»: resta in Posta in arrivo, da leggere
    let promo = read_outcome(&q, Some(&json!({ "choice": "Pubblicità", "confidence": 0.97 })), COLLEAGUE.known());
    assert_eq!(promo.threshold, 0.9, "per i colleghi vale la soglia della rubrica");
    let a = actions(&qs, &[promo.clone(), yes.clone()], COLLEAGUE);
    assert_eq!((a.move_to.as_deref(), a.mark_read, a.colleague.as_deref()), (None, false, Some("Pubblicità")));
    assert!(a.flag, "le altre risposte valgono");
    // Lo stesso per lo spam, anche se un'altra domanda sposterebbe
    let spam = read_outcome(&q, Some(&json!({ "choice": "Spam", "confidence": 0.95 })), true);
    let a = actions(&qs, &[spam, yes.clone()], COLLEAGUE);
    assert_eq!((a.move_to, a.colleague.as_deref()), (None, Some("Spam")));
    // Posta normale di un collega: in Archivio come sempre
    let normal = read_outcome(&q, Some(&json!({ "choice": "Posta normale", "confidence": 0.95 })), true);
    let a = actions(&qs, &[normal, yes], COLLEAGUE);
    assert_eq!((a.move_to.as_deref(), a.colleague), (Some("INBOX.Archivio"), None));
    // Chi è solo in rubrica segue la reazione per la rubrica
    let a = actions(&qs, &[promo, read_outcome(&todo, None, true)], CONTACT);
    assert_eq!((a.move_to.as_deref(), a.colleague), (None, None), "per «Pubblicità» in rubrica: resta dov'è");
    let spam = read_outcome(&q, Some(&json!({ "choice": "Spam", "confidence": 0.95 })), true);
    let a = actions(std::slice::from_ref(&q), &[spam], CONTACT);
    assert_eq!((a.move_to.as_deref(), a.colleague), (Some("INBOX.Promozioni"), None));
}

#[test]
fn body_text_drops_quotes_and_keeps_forwards() {
    let reply = "Va bene, confermo.\n\n\n\nGrazie\n\nIl giorno 28 nov 2026 Mario <m@x.it> ha scritto:\n> Mi confermi?\n> Grazie";
    assert_eq!(body_text(reply), "Va bene, confermo.\n\nGrazie");
    let outlook = "Ecco la fattura di novembre, la trovi allegata.\nDa: Ufficio <u@x.it>\nInviato: lunedì\nOggetto: x";
    assert_eq!(body_text(outlook), "Ecco la fattura di novembre, la trovi allegata.");
    // Un inoltro senza parole: conta quello che c'è sotto
    let forward = "---------- Forwarded message ---------\nFrom: banca@x.it\nIl bonifico di 1.200 euro è stato accreditato sul conto.";
    assert!(body_text(forward).contains("bonifico di 1.200 euro"));
    let long = "a".repeat(MAX_BODY + 50);
    let cut = body_text(&long);
    assert!(cut.ends_with("[… testo tagliato]") && cut.len() < long.len());
}

#[test]
fn state_text_has_what_jev_needs() {
    let m = Incoming {
        from: ("Studio Bianchi".into(), "info@bianchi.example".into()),
        recipients: vec![(String::new(), "ordini@negozio.example".into())],
        subject: "Fattura 118/2026".into(),
        text: "In allegato la fattura.".into(),
        has_attachments: true,
        ..Default::default()
    };
    let s = state_text(&m, CONTACT);
    assert!(s.starts_with("Da: Studio Bianchi <info@bianchi.example> (è nella rubrica)\n"), "{s}");
    assert!(s.contains("A: ordini@negozio.example\n"));
    assert!(s.contains("Oggetto: Fattura 118/2026\n"));
    assert!(s.contains("Allegati: sì\n"));
    assert!(s.ends_with("Testo:\nIn allegato la fattura."));
    assert!(!s.contains("programma"));
    let s = state_text(&m, COLLEAGUE);
    assert!(s.starts_with("Da: Studio Bianchi <info@bianchi.example> (un collega: scrive dallo stesso dominio della mia casella)\n"), "{s}");
    let s = state_text(&m, Sender { contact: true, colleague: true });
    assert!(s.contains("(un collega: scrive dallo stesso dominio della mia casella; è nella rubrica)\n"), "{s}");
    assert!(state_text(&m, NOBODY).starts_with("Da: Studio Bianchi <info@bianchi.example>\n"));
}

#[test]
fn key_is_cleaned_before_saving() {
    assert_eq!(clean_key("  Bearer ts_live_abcdef123456 \n").unwrap(), "ts_live_abcdef123456");
    assert!(clean_key("corta").is_err());
    assert!(clean_key("con uno spazio dentro").is_err());
}

/// Server TypeSafe finto: risponde in ordine con le risposte date e
/// restituisce le richieste ricevute (intestazione Authorization e corpo).
fn fake_jev(replies: Vec<(u16, &'static str)>) -> (String, mpsc::Receiver<(String, Value)>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for (status, body) in replies {
            let Ok(mut request) = server.recv() else { return };
            let auth = request
                .headers()
                .iter()
                .find(|h| h.field.equiv("Authorization"))
                .map(|h| h.value.to_string())
                .unwrap_or_default();
            let mut text = String::new();
            let _ = request.as_reader().read_to_string(&mut text);
            let _ = tx.send((auth, serde_json::from_str(&text).unwrap_or(Value::Null)));
            let header = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap();
            let _ = request.respond(tiny_http::Response::from_string(body).with_status_code(status).with_header(header));
        }
    });
    (format!("http://127.0.0.1:{port}/v1/systemone"), rx)
}

fn jev_at(endpoint: String) -> Jev {
    Jev {
        path: std::env::temp_dir().join("postamon-jev-prova.json"),
        map: Mutex::new(BTreeMap::new()),
        http: client::http().unwrap(),
        endpoint,
    }
}

fn message() -> Incoming {
    Incoming {
        from: ("Ufficio acquisti".into(), "acquisti@fornitore.example".into()),
        subject: "Fattura di novembre".into(),
        text: "Buongiorno, in allegato la fattura.".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn asks_jev_and_reads_the_reply() {
    let (url, rx) = fake_jev(vec![(
        200,
        r#"{"model":"jev-1.14","answers":{"q_a1b2":{"type":"choice","choice":"Fatture","probabilities":{"Fatture":0.93,"Clienti":0.05,"Altro":0.02},"confidence":0.93},"q_c3d4":{"type":"noul","noul":0.1}},"usage":{"input_tokens":214,"output_tokens":0}}"#,
    )]);
    let jev = jev_at(url);
    let ev = jev.evaluate("ts_prova_12345678", &[choice(), noul()], &message(), NOBODY).await.unwrap();
    let (auth, body) = rx.recv().unwrap();
    assert_eq!(auth, "Bearer ts_prova_12345678");
    assert_eq!(body["model"], client::MODEL);
    assert!(body["state"].as_str().unwrap().contains("Oggetto: Fattura di novembre"));
    assert_eq!(body["questions"]["q_a1b2"]["type"], "choice");
    assert_eq!(body["questions"]["q_c3d4"]["type"], "noul");

    assert_eq!((ev.model.as_str(), ev.tokens), ("jev-1.14", 214));
    assert_eq!(ev.outcomes[0].answer.as_deref(), Some("Fatture"));
    assert_eq!(ev.outcomes[1].answer.as_deref(), Some("No"));
    assert_eq!(ev.actions.move_to.as_deref(), Some("Fatture"));
    assert!(!ev.actions.flag);
    assert_eq!(ev.actions.by, ["Cartella"]);
}

#[tokio::test]
async fn key_and_credit_errors_are_final_busy_server_is_retried() {
    let (url, _rx) = fake_jev(vec![(401, r#"{"error":{"message":"invalid api key"}}"#)]);
    let err = jev_at(url).evaluate("k_12345678", &[choice()], &message(), NOBODY).await.err().unwrap();
    assert_eq!(err, client::Failure::Key);
    assert!(err.fatal());

    let (url, _rx) = fake_jev(vec![(402, "{}")]);
    let err = jev_at(url).evaluate("k_12345678", &[choice()], &message(), NOBODY).await.err().unwrap();
    assert!(err.fatal() && err.text().contains("credito"));

    let (url, _rx) = fake_jev(vec![(400, r#"{"detail":"criteria: too many options"}"#)]);
    let err = jev_at(url).evaluate("k_12345678", &[choice()], &message(), NOBODY).await.err().unwrap();
    assert!(!err.fatal() && err.text().contains("too many options"), "{}", err.text());

    // Un 503 e poi la risposta: riprova da solo
    let (url, rx) = fake_jev(vec![(503, "busy"), (200, r#"{"answers":{"q_a1b2":{"choice":"Altro","confidence":0.8}}}"#)]);
    let ev = jev_at(url).evaluate("k_12345678", &[choice()], &message(), NOBODY).await.unwrap();
    assert_eq!(ev.outcomes[0].answer.as_deref(), Some("Altro"));
    assert_eq!(rx.try_iter().count(), 2);
}

#[test]
fn config_round_trip() {
    let path = std::env::temp_dir().join(format!("postamon-jev-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let jev = Jev::load(path.clone()).unwrap();
    assert_eq!(jev.get("info@ds.it"), JevConfig::default());
    let mut off = noul();
    off.enabled = false;
    let cfg = JevConfig { questions: vec![choice(), off] };
    jev.set("info@ds.it", cfg.clone()).unwrap();
    let again = Jev::load(path.clone()).unwrap();
    assert_eq!(again.get("info@ds.it"), cfg);
    assert_eq!(again.enabled("info@ds.it").len(), 1, "solo quelle accese");
    jev.set("info@ds.it", JevConfig::default()).unwrap();
    assert_eq!(Jev::load(path.clone()).unwrap().get("info@ds.it"), JevConfig::default());
    let _ = std::fs::remove_file(path);
}
