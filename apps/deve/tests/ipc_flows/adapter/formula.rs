use super::*;

/// All delimiters change in one intent. A second connection adds a prefix
/// after the editor prepares the edit and before the host commits it.
pub(super) async fn exercise() {
    const SOURCE: &str = r"字 \(a🦀\) and \(b\) end";
    const CONVERTED: &str = "字 $a🦀$ and $b$ end";
    const EDITED: &str = "前字 $a🦀$ and $b$ end";
    const RESTORED: &str = r"前字 \(a🦀\) and \(b\) end";
    let mut f = Fixture::initialized();
    let (front, seen) = behind(&mut f, |_| Fate::Pass);
    let (doc, after, at) = {
        let host = f.start();
        let (mut writer, _) = host.client().await;
        let (mut reader, _) = host.client().await;
        let doc = make_doc(&f, &mut writer, "").await;
        let app = Shell::new(&front);
        let mut s = app.open(doc, 4, true).await;
        assert_eq!(s.view(), "");
        let key = DeviceKey::open(&f.device).unwrap();
        let (other, grant) = second_author(&f, &mut writer, key.public_key()).await;
        let deps = (other, grant, [doc, grant].into());
        let frame = signed_insert(&f, &key, deps, doc, Frontier::root(), 0, SOURCE);
        let typed = committed(
            writer
                .call(&Call::EntrySubmit(f.entry(51, &frame)))
                .await
                .unwrap(),
        );
        s.settled(SOURCE).await;
        assert_eq!(document(&mut reader, At::Tip, doc).await.0, SOURCE);
        s.editor.select(
            0,
            Selection {
                anchor: Pos(6),
                head: Pos(4),
            },
        );
        let plan = s
            .editor
            .frame()
            .unwrap()
            .document
            .convert_delimiters(None)
            .unwrap();
        s.editor
            .apply_plan(1, &plan, deve_editor::CaretTo::Carried)
            .unwrap();
        assert_eq!(s.editor.view().to_string(), CONVERTED);
        assert_eq!(
            s.editor.selection(),
            Selection {
                anchor: Pos(5),
                head: Pos(3)
            }
        );
        let requests = s.editor.requests();
        let edit = sent(requests.clone());
        let Action::Splices(splices) = &edit.action else {
            panic!("expected splices")
        };
        let positions: Vec<_> = splices
            .iter()
            .map(|e| (e.at.0, e.len, e.text.as_str()))
            .collect();
        assert_eq!(
            positions,
            [(2, 2, "$"), (6, 2, "$"), (13, 2, "$"), (16, 2, "$")]
        );
        let prefix = splice(&f, &mut reader, 73, node(doc), typed, (0, 0), "前").await;
        s.now = 2;
        s.send(requests);
        let (result, _) = answer(&mut s).await;
        assert_eq!(result.edit, edit.id);
        let inserted = result.names;
        let messages = writes(&seen, "doc.edit");
        assert_eq!(messages.len(), 1);
        let mut scratch = Scratch::default();
        let cmd = decode(&messages[0], &mut scratch);
        intent(&cmd);
        let r = receipt(&mut reader, &cmd, 8).await;
        let predicted = r
            .ops
            .chunks_exact(2)
            .rev()
            .map(|pair| names(pair[1].op, 0, 1))
            .collect::<Vec<_>>();
        assert_eq!(inserted, predicted);
        s.settled(EDITED).await;
        assert_eq!(s.editor.view().to_string(), EDITED);
        assert_eq!(
            s.editor.selection(),
            Selection {
                anchor: Pos(6),
                head: Pos(4)
            }
        );

        let (text, after, _) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(text, EDITED);
        assert_eq!(after[0], (prefix, 0, 1, AUTHOR));
        let kept = after
            .iter()
            .filter(|r| r.0 == typed)
            .copied()
            .collect::<Vec<_>>();
        let expected =
            [(0, 2), (4, 2), (8, 5), (15, 1), (18, 4)].map(|(off, len)| (typed, off, len, other));
        assert_eq!(kept, expected);
        assert_eq!(after.len(), 10);
        let ink: Vec<_> = after
            .iter()
            .skip(2)
            .step_by(2)
            .map(|&(op, off, len, _)| names(op, off, len))
            .collect();
        assert_eq!(ink, inserted);
        assert!(
            after
                .iter()
                .skip(2)
                .step_by(2)
                .all(|r| r.1 == 0 && r.2 == 1 && r.3 == AUTHOR)
        );

        assert!(s.editor.undo(3).unwrap());
        let undo = submitted(&mut s);
        assert_eq!(undo.action, Action::Undo(edit.step));
        s.now = 4;
        s.settled(RESTORED).await;
        assert_eq!(s.editor.view().to_string(), RESTORED);
        assert!(!s.editor.can_undo());
        let (text, original, _) = document(&mut reader, At::Tip, doc).await;
        assert_eq!(text, RESTORED);
        assert_eq!(original, [(prefix, 0, 1, AUTHOR), (typed, 0, 22, other)]);
        assert!(s.editor.redo(5).unwrap());
        let redo = submitted(&mut s);
        assert_eq!(redo.action, Action::Redo(undo.step));
        s.now = 6;
        s.settled(EDITED).await;
        let (text, redone, heads) = document(&mut reader, At::Tip, doc).await;
        assert_eq!((text.as_str(), &redone), (EDITED, &after));
        for method in ["undo.intent", "redo.ops"] {
            let messages = writes(&seen, method);
            assert_eq!(messages.len(), 1);
            receipt(
                &mut reader,
                &decode(&messages[0], &mut Scratch::default()),
                1,
            )
            .await;
        }
        s.close().await;
        app.stop().await;
        (doc, after, heads)
    };
    let host = f.start();
    let (mut reader, _) = host.client().await;
    assert_eq!(
        document(&mut reader, At::Tip, doc).await,
        (EDITED.into(), after, at)
    );
}
