use super::*;
use snow_draw_engine_core::{ColorRgba8, DrawRect};
use snow_draw_engine_document::{
    AutoFilterRegion, AutoFilterRegionRecord, CanvasFilterType, ElementKind, ElementMeta,
    FilterData, MosaicPaint, Transaction,
};
use snow_draw_engine_editor::FILTER_STYLE_PROPERTY_STRENGTH;

use snow_draw_engine_interaction::{
    Modifiers, PointerButton, PointerButtons, PointerDevice, PointerEvent, PointerEventType,
    WheelDeltaKind, WheelEvent,
};

fn pointer(
    e: &mut Engine,
    v: ViewportId,
    kind: PointerEventType,
    x: f64,
    y: f64,
) -> InteractionOutput {
    e.process_input(
        v,
        InputEvent::Pointer(PointerEvent {
            pressure: None,
            timestamp_ms: 0,
            pointer_id: 1,
            event_type: kind,
            device: PointerDevice::Mouse,
            position: Point::new(x, y),
            button: matches!(kind, PointerEventType::Down | PointerEventType::Up)
                .then_some(PointerButton::Primary),
            buttons: if kind == PointerEventType::Up {
                PointerButtons::default()
            } else {
                PointerButtons(PointerButtons::PRIMARY)
            },
            modifiers: Modifiers::default(),
        }),
    )
    .unwrap()
}

fn wheel(x: f64, y: f64, delta: f64) -> InputEvent {
    InputEvent::Wheel(WheelEvent {
        position: Point::new(x, y),
        delta: crate::Vector2 { x: 0.0, y: delta },
        delta_kind: WheelDeltaKind::Angle,
        modifiers: Default::default(),
    })
}

fn record(x: f64) -> AutoFilterRegionRecord {
    AutoFilterRegionRecord {
        source_bounds: DrawRect::new(x, 0.0, x + 200.0, 200.0),
        regions: vec![
            AutoFilterRegion {
                id: 1,
                bounds: DrawRect::new(x, 0.0, x + 100.0, 100.0),
                category: "image".into(),
            },
            AutoFilterRegion {
                id: 2,
                bounds: DrawRect::new(x + 20.0, 20.0, x + 40.0, 40.0),
                category: "text".into(),
            },
        ],
    }
}
fn engine() -> (Engine, ViewportId) {
    let mut engine = Engine::new(EngineConfig::default());
    let viewport = engine.create_viewport(ViewportConfig::default()).unwrap();
    engine
        .set_viewport_active_tool(viewport, ActiveTool::AutoFilter)
        .unwrap();
    (engine, viewport)
}
fn apply(engine: &mut Engine, viewport: ViewportId, transaction: Transaction) {
    engine
        .apply_editor_command(
            viewport,
            EditorCommand::ApplyTransaction(ApplyTransactionCommand {
                transaction,
                history_undo_snapshot: None,
                created_selection_target: None,
            }),
        )
        .unwrap();
}

#[test]
fn smart_erase_order_strength_history_and_session() {
    use snow_draw_engine_document::PenFilterData;
    let (mut e, v) = engine();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    let auto = e.model.auto_filter_fill(2).unwrap().0;
    let ordinary = e.model.peek_next_element_id();
    let mut t = Transaction::new("ordinary");
    t.insert_filter(ordinary, ElementMeta::default(), FilterData::default());
    apply(&mut e, v, t);
    let first = e.model.peek_next_element_id();
    let mut t = Transaction::new("smart rectangle");
    t.insert_filter(
        first,
        ElementMeta::default(),
        FilterData {
            paint: MosaicPaint::effect(CanvasFilterType::SmartErase, 0.99),

            rotation: 0.5,
            opacity: 0.6,
            ..FilterData::default()
        },
    );
    apply(&mut e, v, t);
    let second = e.model.peek_next_element_id();
    let mut t = Transaction::new("smart pen");
    t.insert_pen_filter(
        second,
        ElementMeta::default(),
        PenFilterData {
            paint: MosaicPaint::effect(CanvasFilterType::SmartErase, 0.1),

            ..PenFilterData::default()
        },
    );
    apply(&mut e, v, t);
    assert_eq!(e.model.paint_order(), &[first, second, auto, ordinary]);
    assert_eq!(
        e.model.filter(first).unwrap().paint,
        MosaicPaint::effect(CanvasFilterType::SmartErase, 0.5)
    );
    assert_eq!(
        e.model.pen_filter(second).unwrap().paint,
        MosaicPaint::effect(CanvasFilterType::SmartErase, 0.5)
    );
    let mut t = Transaction::new("attempt reverse fixed layer");
    t.reorder_elements(vec![second], 0);
    apply(&mut e, v, t);
    assert_eq!(e.model.paint_order(), &[first, second, auto, ordinary]);
    e.select_element_with_viewport_changes(v, first).unwrap();
    let before = e.serialize_document_history().unwrap();
    let mut style = e.editor.filter_style(&e.model);
    style.strength = 0.1;
    let command = e
        .editor
        .set_filter_style(&e.model, style, FILTER_STYLE_PROPERTY_STRENGTH)
        .unwrap();
    assert!(command.is_none());
    assert_eq!(before, e.serialize_document_history().unwrap());
    e.delete_selected_with_viewport_changes(v).unwrap();
    e.undo().unwrap();
    assert_eq!(e.model.paint_order(), &[first, second, auto, ordinary]);
    e.redo().unwrap();
    assert_eq!(e.model.paint_order(), &[second, auto, ordinary]);
    e.undo().unwrap();
    e.model
        .document()
        .validate_session()
        .expect("current document valid");
    e.history.validate_session(&e.model).expect("history valid");
    snow_draw_engine_editor::EditorSession::from_persisted(e.editor.persisted())
        .expect("editor valid");
    let serialized = e.serialize_document_session().unwrap();
    let mut restored =
        Engine::from_serialized_document_session_with_config(&serialized, EngineConfig::default())
            .unwrap();
    assert_eq!(
        restored.model.paint_order(),
        &[first, second, auto, ordinary]
    );
    let items = restored.smart_erase_items();
    assert_eq!(
        items.len(),
        2,
        "uncropped descriptors must not depend on viewport visibility"
    );
    assert_eq!(CanvasFilterType::SmartErase as u32, 5);
    assert_eq!(
        serde_json::to_value(CanvasFilterType::SmartErase).unwrap(),
        "SmartErase"
    );
    assert_eq!(restored.model.filter(first).unwrap().rotation, 0.5);
    assert_eq!(restored.model.filter(first).unwrap().opacity, 0.6);
}

#[test]
fn smart_erase_sparse_sync_preserves_uncropped_creation_selection_and_document_changes() {
    use crate::SceneDisplayItem;
    use snow_draw_engine_document::PenFilterData;
    fn assert_matches_full_presentation(e: &mut Engine, v: ViewportId, count: usize, phase: u32) {
        let presentation = e
            .editor
            .presentation_state(&e.model, &e.viewport_slot(v).unwrap().view);
        let expected = snow_draw_engine_scene::smart_erase_items(&e.model, &presentation);
        let actual = e.smart_erase_items();
        assert_eq!(actual, expected);
        assert_eq!(actual.len(), count);
        assert!(actual.iter().any(|item| {
            matches!(item, SceneDisplayItem::Filter(filter) if filter.filter.render_phase == phase)
        }));
        assert!(actual.iter().all(|item| {
            matches!(item, SceneDisplayItem::Filter(filter) if filter.filter.strength == 0.5)
        }));
    }

    let (mut e, v) = engine();
    e.set_viewport_surface_size(v, 800, 600).unwrap();
    let first = e.model.peek_next_element_id();
    let mut transaction = Transaction::new("offscreen Smart Erase rectangle");
    transaction.insert_filter(
        first,
        ElementMeta::default(),
        FilterData {
            center: Point::new(10000.0, 10000.0),
            width: 100.0,
            height: 80.0,
            paint: MosaicPaint::effect(CanvasFilterType::SmartErase, 0.5),
            opacity: 0.6,
            ..Default::default()
        },
    );
    apply(&mut e, v, transaction);
    let second = e.model.peek_next_element_id();
    let mut transaction = Transaction::new("offscreen Smart Erase pen");
    transaction.insert_pen_filter(
        second,
        ElementMeta::default(),
        PenFilterData::from_global_points(
            &[Point::new(10500.0, 10000.0), Point::new(10540.0, 10020.0)],
            CanvasFilterType::SmartErase,
            0.5,
            20.0,
            1.0,
        )
        .unwrap(),
    );
    apply(&mut e, v, transaction);
    assert_matches_full_presentation(&mut e, v, 2, 0);

    for tool in [ActiveTool::RectangleFilter, ActiveTool::PenFilter] {
        e.set_viewport_active_tool(v, tool).unwrap();
        e.set_viewport_filter_creation_style(
            v,
            FilterStyle {
                filter_type: CanvasFilterType::SmartErase,
                stroke_width: 20.0,
                ..Default::default()
            },
            snow_draw_engine_editor::FILTER_STYLE_PROPERTY_ALL,
            tool,
        )
        .unwrap();
        pointer(&mut e, v, PointerEventType::Down, 440.0, 340.0);
        pointer(&mut e, v, PointerEventType::Move, 520.0, 400.0);
        assert_matches_full_presentation(&mut e, v, 3, 1);
        e.process_input(v, InputEvent::FocusLost).unwrap();
        assert_matches_full_presentation(&mut e, v, 2, 0);
    }

    e.set_viewport_active_tool(v, ActiveTool::Select).unwrap();
    e.set_viewport_camera(
        v,
        Camera {
            center: Point::new(10000.0, 10000.0),
            zoom: 1.0,
        },
    )
    .unwrap();
    e.select_element_with_viewport_changes(v, first).unwrap();
    pointer(&mut e, v, PointerEventType::Down, 400.0, 300.0);
    pointer(&mut e, v, PointerEventType::Move, 440.0, 320.0);
    assert_matches_full_presentation(&mut e, v, 2, 2);
    pointer(&mut e, v, PointerEventType::Up, 440.0, 320.0);
    assert_eq!(
        e.model.filter(first).unwrap().center,
        Point::new(10040.0, 10020.0)
    );
    assert_matches_full_presentation(&mut e, v, 2, 0);
    e.set_viewport_camera(
        v,
        Camera {
            center: Point::default(),
            zoom: 1.0,
        },
    )
    .unwrap();
    assert_matches_full_presentation(&mut e, v, 2, 0);
    e.delete_selected_with_viewport_changes(v).unwrap();
    assert_matches_full_presentation(&mut e, v, 1, 0);
    e.undo().unwrap();
    assert_matches_full_presentation(&mut e, v, 2, 0);
}

#[test]
fn smart_erase_auto_fill_is_rejected_atomically() {
    let (mut e, v) = engine();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    let before = e.serialize_document_history().unwrap();
    let t = e
        .model
        .auto_filter_fill_transaction(&[1, 2], CanvasFilterType::SmartErase, 0.5, false);
    assert!(e.model.apply_transaction(t).is_err());
    assert_eq!(before, e.serialize_document_history().unwrap());
}

#[test]
fn smart_erase_conversion_undo_restores_previous_layer_order() {
    let (mut e, v) = engine();
    let first = e.model.peek_next_element_id();
    let mut t = Transaction::new("first ordinary");
    t.insert_filter(first, ElementMeta::default(), FilterData::default());
    apply(&mut e, v, t);
    let second = e.model.peek_next_element_id();
    let mut t = Transaction::new("second ordinary");
    t.insert_filter(second, ElementMeta::default(), FilterData::default());
    apply(&mut e, v, t);
    let mut t = Transaction::new("convert to smart");
    t.update_filter(
        second,
        FilterData {
            paint: MosaicPaint::effect(CanvasFilterType::SmartErase, 0.5),
            ..FilterData::default()
        },
    );
    apply(&mut e, v, t);
    assert_eq!(e.model.paint_order(), &[second, first]);
    e.undo().unwrap();
    assert_eq!(e.model.paint_order(), &[first, second]);
    e.redo().unwrap();
    assert_eq!(e.model.paint_order(), &[second, first]);
    e.history.validate_session(&e.model).unwrap();
}

#[test]
fn auto_filter_empty_identification_and_generation_are_history_aware() {
    let (mut e, v) = engine();
    let generation = e.auto_filter_generation();
    let mut empty = record(0.0);
    empty.regions.clear();
    e.set_auto_filter_regions(v, Some(empty)).unwrap();
    assert!(e.auto_filter_regions().unwrap().regions.is_empty());
    assert_ne!(generation, e.auto_filter_generation());
    e.undo().unwrap();
    assert!(e.auto_filter_regions().is_none());
    assert_ne!(generation, e.auto_filter_generation());
    assert!(!e.history_state().can_undo);
    e.redo().unwrap();
    assert!(e.auto_filter_regions().is_some());
}

#[test]
fn auto_filter_reset_undo_restores_previous_regions_and_fills() {
    let (mut e, v) = engine();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    let original = *e.model.auto_filter_fill(2).unwrap().1;
    e.set_auto_filter_regions(v, None).unwrap();
    assert!(e.model.paint_order().is_empty());
    e.set_auto_filter_regions(v, Some(record(250.0))).unwrap();
    e.undo().unwrap();
    assert!(e.auto_filter_regions().is_none());
    e.undo().unwrap();
    assert_eq!(e.auto_filter_regions(), Some(&record(0.0)));
    assert_eq!(*e.model.auto_filter_fill(2).unwrap().1, original);
    e.redo().unwrap();
    assert!(e.model.auto_filter_fill(2).is_none());
}

#[test]
fn auto_filter_marquee_updates_strength_and_removes_only_matching_fills() {
    let (mut e, v) = engine();
    e.set_viewport_surface_size(v, 400, 400).unwrap();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    e.fill_auto_filter_category(v, "image").unwrap();
    let t = e
        .model
        .auto_filter_fill_transaction(&[2], CanvasFilterType::Mosaic, 0.2, true);
    apply(&mut e, v, t);
    let (id, original) = e.model.auto_filter_fill(2).unwrap();
    let original = *original;
    let updated = FilterData {
        paint: e.model.auto_filter_fill(1).unwrap().1.paint,
        ..original
    };

    pointer(&mut e, v, PointerEventType::Down, 225.0, 225.0);
    pointer(&mut e, v, PointerEventType::Move, 245.0, 245.0);
    let highlights = e
        .editor
        .presentation_state(&e.model, &e.viewport_slot(v).unwrap().view)
        .auto_filter_highlights;
    assert_eq!(highlights.len(), 2);
    assert_eq!(highlights[0].stroke.g, 196);
    assert_eq!(highlights[1].stroke.r, 255);
    pointer(&mut e, v, PointerEventType::Up, 245.0, 245.0);
    assert!(e.model.auto_filter_fill(1).is_none());
    assert_eq!(e.model.auto_filter_fill(2), Some((id, &updated)));
    e.undo().unwrap();
    assert!(e.model.auto_filter_fill(1).is_some());
    assert_eq!(e.model.auto_filter_fill(2), Some((id, &original)));
    e.redo().unwrap();
    assert!(e.model.auto_filter_fill(1).is_none());
    assert_eq!(e.model.auto_filter_fill(2), Some((id, &updated)));
}

#[test]
fn auto_filter_wheel_round_trip_preserves_toggle() {
    let (mut e, v) = engine();
    e.set_viewport_surface_size(v, 400, 400).unwrap();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    e.set_viewport_filter_style(
        v,
        FilterStyle {
            strength: 0.12,
            ..Default::default()
        },
        FILTER_STYLE_PROPERTY_STRENGTH,
    )
    .unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    e.process_input(v, wheel(230.0, 230.0, 120.0)).unwrap();
    e.process_input(v, wheel(230.0, 230.0, -120.0)).unwrap();
    pointer(&mut e, v, PointerEventType::Down, 230.0, 230.0);
    pointer(&mut e, v, PointerEventType::Up, 230.0, 230.0);
    assert!(e.model.auto_filter_fill(2).is_none());
}

#[test]
fn auto_filter_wheel_refreshes_stationary_hover() {
    let (mut e, v) = engine();
    e.set_viewport_surface_size(v, 400, 400).unwrap();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    pointer(&mut e, v, PointerEventType::Move, 230.0, 230.0);
    let hover_stroke = |e: &Engine| {
        let patch = e.acquire_patch(v, None).unwrap();
        let [crate::OverlayDisplayItem::Rectangle(highlight)] =
            patch.overlay.ops[0].insert_items.as_slice()
        else {
            panic!("expected a single auto-filter highlight");
        };
        highlight.stroke
    };
    assert_eq!(hover_stroke(&e).g, 196);
    let update = e
        .process_input_with_viewport_changes(v, wheel(230.0, 230.0, 120.0))
        .unwrap();
    assert_eq!(update.changed_viewports, vec![v]);
    assert_eq!(hover_stroke(&e).r, 255);
    e.process_input(v, wheel(230.0, 230.0, -120.0)).unwrap();
    assert_eq!(hover_stroke(&e).g, 196);
}

#[test]
fn auto_filter_toggle_compares_effect_type_and_normalized_strength() {
    let (mut e, v) = engine();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    let toggle = |e: &mut Engine, effect, strength| {
        let t = e
            .model
            .auto_filter_fill_transaction(&[2], effect, strength, true);
        apply(e, v, t);
    };
    toggle(&mut e, CanvasFilterType::Mosaic, 1.0);
    let id = e.model.auto_filter_fill(2).unwrap().0;
    toggle(&mut e, CanvasFilterType::Inversion, 1.0);
    assert_eq!(
        e.model.filter(id).unwrap().paint.effect_type(),
        Some(CanvasFilterType::Inversion)
    );
    e.undo().unwrap();
    assert_eq!(
        e.model.filter(id).unwrap().paint.effect_type(),
        Some(CanvasFilterType::Mosaic)
    );
    toggle(&mut e, CanvasFilterType::Mosaic, 1.5);
    assert!(e.model.auto_filter_fill(2).is_none());
    for fixed in [CanvasFilterType::Grayscale, CanvasFilterType::Inversion] {
        toggle(&mut e, fixed, 0.1);
        toggle(&mut e, fixed, 0.8);
        assert!(e.model.auto_filter_fill(2).is_none());
    }
}

#[test]
fn auto_filter_fills_are_unselectable_bottommost_and_survive_sessions() {
    let (mut e, v) = engine();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    let generation = e.auto_filter_generation();
    let id = e.model.peek_next_element_id();
    let mut t = Transaction::new("rectangle");
    t.insert_filter(id, ElementMeta::default(), FilterData::default());
    apply(&mut e, v, t);
    assert_eq!(generation, e.auto_filter_generation());
    e.fill_auto_filter_category(v, "text").unwrap();
    let fill = e.model.auto_filter_fill(2).unwrap().0;
    assert_eq!(e.model.paint_order()[0], fill);
    assert_eq!(
        e.model.element(fill).unwrap().data.kind(),
        ElementKind::AutoFilter
    );
    e.select_element_with_viewport_changes(v, fill).unwrap();
    assert!(e.selected_ids().is_empty());
    e.select_element_with_viewport_changes(v, id).unwrap();
    let mut t = Transaction::new("send back");
    t.reorder_elements(vec![id], 0);
    apply(&mut e, v, t);
    assert_eq!(e.model.paint_order()[0], fill);
    let session = e.serialize_document_session().unwrap();
    let restored =
        Engine::from_serialized_document_session_with_config(&session, EngineConfig::default())
            .unwrap();
    assert_eq!(e.model.document(), restored.model.document());
    assert!(restored.model.auto_filter_fill(2).is_some());
    assert_eq!(record(0.0).region_at(Point::new(25.0, 25.0)).unwrap().id, 2);
}

#[test]
fn auto_filter_legacy_sessions_and_history_default_to_unidentified() {
    let (mut e, v) = engine();
    let id = e.model.peek_next_element_id();
    let mut t = Transaction::new("legacy filter");
    t.insert_filter(id, ElementMeta::default(), FilterData::default());
    apply(&mut e, v, t);
    for version in [1, 2] {
        for history_only in [false, true] {
            let bytes = if history_only {
                std::sync::Arc::new(e.serialize_document_history().unwrap())
            } else {
                e.serialize_document_session().unwrap()
            };
            let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            json["schemaVersion"] = version.into();
            json["document"]
                .as_object_mut()
                .unwrap()
                .remove("auto_filter_regions");
            let bytes = serde_json::to_vec(&json).unwrap();
            let mut restored = if history_only {
                Engine::from_serialized_document_history_with_config(
                    &bytes,
                    EngineConfig::default(),
                )
            } else {
                Engine::from_serialized_document_session_with_config(
                    &bytes,
                    EngineConfig::default(),
                )
            }
            .unwrap();
            assert!(restored.auto_filter_regions().is_none());
            assert!(restored.model.filter(id).is_ok());
            restored.undo().unwrap();
            assert!(restored.model.paint_order().is_empty());
            restored.redo().unwrap();
            assert!(restored.model.filter(id).is_ok());
        }
    }
}

#[test]
fn auto_filter_rejects_invalid_records_without_history_or_generation_change() {
    let (mut e, v) = engine();
    let generation = e.auto_filter_generation();
    let mut invalid = record(0.0);
    invalid.regions[1].id = invalid.regions[0].id;
    assert!(e.set_auto_filter_regions(v, Some(invalid)).is_err());
    assert_eq!(generation, e.auto_filter_generation());
    assert!(!e.history_state().can_undo);
    assert!(e.auto_filter_regions().is_none());
}

#[test]
fn auto_filter_category_actions_have_independent_history_and_skip_noops() {
    let (mut e, v) = engine();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    e.fill_auto_filter_category(v, "missing").unwrap();
    e.undo().unwrap();
    assert!(e.model.auto_filter_fill(2).is_none());
    assert!(e.auto_filter_regions().is_some());
    e.redo().unwrap();
    for strength in [0.2, 0.8] {
        let mut style = e.viewport_style_toolbar_state(v).unwrap().filter_style;
        style.strength = strength;
        e.set_viewport_filter_style(v, style, FILTER_STYLE_PROPERTY_STRENGTH)
            .unwrap();
        e.fill_auto_filter_category(v, "text").unwrap();
    }
    e.undo().unwrap();
    assert_eq!(
        e.model.auto_filter_fill(2).unwrap().1.paint,
        MosaicPaint::effect(CanvasFilterType::Mosaic, 0.2)
    );
    e.undo().unwrap();
    assert_eq!(
        e.model.auto_filter_fill(2).unwrap().1.paint,
        MosaicPaint::effect(CanvasFilterType::Mosaic, 0.5)
    );
}

#[test]
fn auto_filter_shared_default_survives_selected_filter_style_undo() {
    let (mut e, v) = engine();
    let id = e.model.peek_next_element_id();
    let mut t = Transaction::new("older filter");
    t.insert_filter(
        id,
        ElementMeta::default(),
        FilterData {
            paint: MosaicPaint::effect(CanvasFilterType::Mosaic, 0.2),
            ..FilterData::default()
        },
    );
    apply(&mut e, v, t);
    e.set_viewport_active_tool(v, ActiveTool::Select).unwrap();
    e.select_element_with_viewport_changes(v, id).unwrap();
    assert_eq!(
        e.viewport_style_toolbar_state(v)
            .unwrap()
            .filter_style
            .strength,
        0.2
    );
    e.set_viewport_active_tool(v, ActiveTool::AutoFilter)
        .unwrap();
    assert_eq!(
        e.viewport_style_toolbar_state(v)
            .unwrap()
            .filter_style
            .strength,
        0.5
    );
    e.set_viewport_active_tool(v, ActiveTool::Select).unwrap();
    e.select_element_with_viewport_changes(v, id).unwrap();
    let mut style = e.viewport_style_toolbar_state(v).unwrap().filter_style;
    style.strength = 0.8;
    e.set_viewport_filter_style(v, style, FILTER_STYLE_PROPERTY_STRENGTH)
        .unwrap();
    assert_eq!(
        e.model.filter(id).unwrap().paint,
        MosaicPaint::effect(CanvasFilterType::Mosaic, 0.8)
    );
    e.undo().unwrap();
    assert_eq!(
        e.model.filter(id).unwrap().paint,
        MosaicPaint::effect(CanvasFilterType::Mosaic, 0.2)
    );
    e.set_viewport_active_tool(v, ActiveTool::AutoFilter)
        .unwrap();
    assert_eq!(
        e.viewport_style_toolbar_state(v)
            .unwrap()
            .filter_style
            .strength,
        0.8
    );
    e.set_viewport_active_tool(v, ActiveTool::PenFilter)
        .unwrap();
    assert_eq!(
        e.viewport_style_toolbar_state(v)
            .unwrap()
            .filter_style
            .strength,
        0.8
    );
}

#[test]
fn solid_pen_filter_and_free_draw_respect_pointer_capture_on_finish_and_cancel() {
    use snow_draw_engine_interaction::PointerCaptureCommand::{Capture, NoChange, Release};
    for (enabled, start, end) in [(false, NoChange, NoChange), (true, Capture(1), Release)] {
        let mut e = Engine::default();
        let v = e
            .create_viewport(ViewportConfig {
                engine: ViewEngineConfig {
                    enable_pointer_capture: enabled,
                    ..Default::default()
                },
            })
            .unwrap();
        e.set_viewport_surface_size(v, 400, 400).unwrap();
        e.set_viewport_filter_creation_style(
            v,
            FilterStyle {
                solid_fill: true,
                ..Default::default()
            },
            snow_draw_engine_editor::FILTER_STYLE_PROPERTY_TYPE,
            ActiveTool::PenFilter,
        )
        .unwrap();
        for (tool, x) in [
            (ActiveTool::PenFilter, 100.0),
            (ActiveTool::FreeDraw, 220.0),
        ] {
            e.set_viewport_active_tool(v, tool).unwrap();
            for finish in [PointerEventType::Cancel, PointerEventType::Up] {
                let down = pointer(&mut e, v, PointerEventType::Down, x, 220.0);
                assert_eq!(down.capture, start);
                assert_eq!(e.has_pointer_capture(), enabled);
                pointer(&mut e, v, PointerEventType::Move, x, 240.0);
                let finished = pointer(&mut e, v, finish, x, 260.0);
                assert!(finished.consumed);
                assert_eq!(finished.capture, end);
                assert!(!e.has_pointer_capture());
            }
        }
    }
}

#[test]
fn solid_pen_filter_width_follows_wheel_during_drag() {
    let (mut e, v) = engine();
    e.set_viewport_surface_size(v, 800, 600).unwrap();
    e.set_viewport_active_tool(v, ActiveTool::PenFilter)
        .unwrap();
    e.set_viewport_filter_style(
        v,
        FilterStyle {
            solid_fill: true,
            stroke_width: 16.0,
            ..Default::default()
        },
        snow_draw_engine_editor::FILTER_STYLE_PROPERTY_ALL,
    )
    .unwrap();
    pointer(&mut e, v, PointerEventType::Down, 240.0, 220.0);
    pointer(&mut e, v, PointerEventType::Move, 300.0, 280.0);
    e.process_input(v, wheel(300.0, 280.0, 120.0)).unwrap();
    let assert_width = |e: &Engine| {
        let patch = e.acquire_patch(v, None).unwrap();
        let crate::SceneDisplayItem::Arrow(stroke) = &patch.scene.ops[0].insert_items[0] else {
            panic!("expected a solid pen stroke");
        };
        assert_eq!(stroke.stroke_width, 17.0);
    };
    assert_width(&e);
    pointer(&mut e, v, PointerEventType::Move, 360.0, 340.0);
    assert_width(&e);
    pointer(&mut e, v, PointerEventType::Up, 410.0, 390.0);
    assert_width(&e);
    assert_eq!(
        e.model
            .pen_filter(e.model.paint_order()[0])
            .unwrap()
            .stroke_width,
        17.0
    );
}

#[test]
fn curved_pen_filter_effect_change_repaints_the_entire_stroke() {
    use snow_draw_engine_document::PenFilterData;
    use snow_draw_engine_editor::FILTER_STYLE_PROPERTY_TYPE;
    let (mut e, v) = engine();
    e.set_viewport_surface_size(v, 800, 600).unwrap();
    e.set_viewport_active_tool(v, ActiveTool::Select).unwrap();
    let id = e.model.peek_next_element_id();
    let mut insert = Transaction::new("closed solid brush");
    insert.insert_pen_filter(
        id,
        ElementMeta::default(),
        PenFilterData {
            x: -100.0,
            y: -100.0,
            width: 200.0,
            height: 200.0,
            points: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            segment_modes: vec![crate::PathSegmentMode::Curve; 4],
            closed: true,
            stroke_width: 4.0,
            paint: MosaicPaint::solid(FilterStyle::default().solid_fill_color),
            ..Default::default()
        },
    );
    apply(&mut e, v, insert);
    e.select_element_with_viewport_changes(v, id).unwrap();
    let change_effect = |e: &mut Engine, filter_type| {
        e.set_viewport_filter_style(
            v,
            FilterStyle {
                filter_type,
                ..Default::default()
            },
            FILTER_STYLE_PROPERTY_TYPE,
        )
        .unwrap();
    };
    change_effect(&mut e, CanvasFilterType::Inversion);
    let before = e.acquire_patch(v, None).unwrap();
    let cursor = crate::PatchCursor {
        scene_revision: crate::SceneRevision(before.scene.revision),
        overlay_revision: crate::OverlayRevision(before.overlay.revision),
        decoration_revision: crate::DecorationRevision(before.decoration.revision),
    };
    change_effect(&mut e, CanvasFilterType::Grayscale);
    let patch = e.acquire_patch(v, Some(cursor)).unwrap();
    assert!(!patch.scene.reset);
    // The 200-wide square bows out by 25 on all sides, plus a 2-pixel stroke radius.
    for (x, y) in [
        (273.0, 300.0),
        (527.0, 300.0),
        (400.0, 173.0),
        (400.0, 427.0),
    ] {
        assert!(
            patch
                .scene
                .dirty_regions
                .iter()
                .any(|r| r.min_x <= x && x <= r.max_x && r.min_y <= y && y <= r.max_y)
        );
    }
}

#[test]
fn solid_fill_filter_tool_uses_only_regular_geometry_in_preview_and_commit() {
    use crate::SceneDisplayItem;
    use snow_draw_engine_core::ColorRgba8;
    use snow_draw_engine_editor::{FILTER_STYLE_PROPERTY_ALL, FILTER_STYLE_PROPERTY_TYPE};
    for tool in [ActiveTool::RectangleFilter, ActiveTool::PenFilter] {
        let (mut e, v) = engine();
        e.set_viewport_surface_size(v, 800, 600).unwrap();
        e.set_viewport_active_tool(v, tool).unwrap();
        let color = ColorRgba8 {
            r: 71,
            g: 84,
            b: 96,
            a: 147,
        };
        let style = FilterStyle {
            solid_fill: true,
            solid_fill_color: color,
            stroke_width: 24.0,
            opacity: 0.7,
            strength: 0.36,
            ..Default::default()
        };
        e.set_viewport_filter_creation_style(v, style, FILTER_STYLE_PROPERTY_ALL, tool)
            .unwrap();
        pointer(&mut e, v, PointerEventType::Down, 420.0, 320.0);
        pointer(&mut e, v, PointerEventType::Move, 480.0, 420.0);
        pointer(&mut e, v, PointerEventType::Move, 520.0, 400.0);
        for committed in [false, true] {
            if committed {
                pointer(&mut e, v, PointerEventType::Up, 520.0, 400.0);
            }
            let patch = e.acquire_patch(v, None).unwrap();
            assert_eq!(patch.scene_render_plan, Some(Vec::new()));
            assert!(patch.pen_filter_geometry_ops.is_empty());
            let items = patch
                .scene
                .ops
                .iter()
                .flat_map(|op| &op.insert_items)
                .collect::<Vec<_>>();
            match items.as_slice() {
                [SceneDisplayItem::Rectangle(r)] if tool == ActiveTool::RectangleFilter => {
                    assert_eq!(r.fill, color);
                    assert_eq!(r.stroke_width, 0.0);
                    assert_eq!(r.opacity, 0.7);
                }
                [SceneDisplayItem::Arrow(s)] if tool == ActiveTool::PenFilter => {
                    assert!(s.is_free_draw);
                    assert_eq!(s.stroke, color);
                    assert_eq!(s.stroke_width, 24.0);
                    assert_eq!(s.opacity, 0.7);
                }
                _ => panic!("unexpected Solid fill geometry: {items:?}"),
            }
            assert!(e.smart_erase_items().is_empty());
        }
        let id = e.model.paint_order()[0];
        let original = e.model.element(id).unwrap().data.clone();
        assert_eq!(original.mosaic_paint(), Some(MosaicPaint::solid(color)));
        if let snow_draw_engine_document::ElementData::PenFilter(stroke) = &original {
            assert!(
                stroke
                    .segment_modes
                    .contains(&snow_draw_engine_core::PathSegmentMode::Curve)
            );
            assert!(stroke.coverage_points().len() > stroke.points.len());
        }
        e.select_element_with_viewport_changes(v, id).unwrap();
        let selected = e.viewport_style_toolbar_state(v).unwrap().filter_style;
        assert!(selected.solid_fill);
        assert_eq!(selected.solid_fill_color, color);
        e.set_viewport_filter_style(
            v,
            FilterStyle {
                filter_type: CanvasFilterType::Inversion,
                solid_fill: false,
                ..selected
            },
            FILTER_STYLE_PROPERTY_TYPE,
        )
        .unwrap();
        assert_eq!(
            e.model.element(id).unwrap().data.mosaic_paint(),
            Some(MosaicPaint::effect(CanvasFilterType::Inversion, 0.36))
        );
        assert_eq!(
            e.viewport_style_toolbar_state(v)
                .unwrap()
                .filter_style
                .strength,
            0.36
        );
        e.undo().unwrap();
        assert_eq!(&e.model.element(id).unwrap().data, &original);
        e.redo().unwrap();
        assert_eq!(
            e.model.element(id).unwrap().data.mosaic_paint(),
            Some(MosaicPaint::effect(CanvasFilterType::Inversion, 0.36))
        );
        e.set_viewport_filter_style(v, style, FILTER_STYLE_PROPERTY_TYPE)
            .unwrap();
        assert_eq!(&e.model.element(id).unwrap().data, &original);
        let session = e.serialize_document_session().unwrap();
        let history = e.serialize_document_history().unwrap();
        let template = e.serialize_selected_draw_template().unwrap();
        for mut restored in [
            Engine::from_serialized_document_session_with_config(&session, EngineConfig::default())
                .unwrap(),
            Engine::from_serialized_document_history_with_config(&history, EngineConfig::default())
                .unwrap(),
        ] {
            assert_eq!(&restored.model.element(id).unwrap().data, &original);
            restored.undo().unwrap();
            assert_eq!(
                restored.model.element(id).unwrap().data.mosaic_paint(),
                Some(MosaicPaint::effect(CanvasFilterType::Inversion, 0.36))
            );
            restored.redo().unwrap();
            assert_eq!(&restored.model.element(id).unwrap().data, &original);
        }
        let center = e.model.element_bounds(id).unwrap().center();
        e.insert_draw_template_with_viewport_changes(v, &template, center)
            .unwrap();
        let clone_id = e.selected_ids()[0];
        assert_ne!(clone_id, id);
        assert_eq!(&e.model.element(clone_id).unwrap().data, &original);
    }
}

#[test]
fn auto_filter_solid_fill_recolors_in_place_and_toggles_only_matching_rgba() {
    use snow_draw_engine_editor::{FILTER_STYLE_PROPERTY_COLOR, FILTER_STYLE_PROPERTY_TYPE};
    let (mut e, v) = engine();
    e.set_viewport_surface_size(v, 400, 400).unwrap();
    e.set_auto_filter_regions(v, Some(record(0.0))).unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    let id = e.model.auto_filter_fill(2).unwrap().0;
    let mut style = FilterStyle {
        solid_fill: true,
        ..Default::default()
    };
    e.set_viewport_filter_style(v, style, FILTER_STYLE_PROPERTY_TYPE)
        .unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    assert_eq!(e.model.element_kind(id).unwrap(), ElementKind::AutoFilter);
    assert_eq!(
        e.model.filter(id).unwrap().paint,
        MosaicPaint::solid(style.solid_fill_color)
    );
    e.select_element_with_viewport_changes(v, id).unwrap();
    assert!(e.selected_ids().is_empty());
    style.solid_fill_color.a = 82;
    e.set_viewport_filter_style(v, style, FILTER_STYLE_PROPERTY_COLOR)
        .unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    assert_eq!(
        e.model.filter(id).unwrap().paint,
        MosaicPaint::solid(style.solid_fill_color)
    );
    let session = e.serialize_document_session().unwrap();
    let restored =
        Engine::from_serialized_document_session_with_config(&session, EngineConfig::default())
            .unwrap();
    assert_eq!(restored.model.document(), e.model.document());
    let click = |e: &mut Engine| {
        pointer(e, v, PointerEventType::Down, 230.0, 230.0);
        pointer(e, v, PointerEventType::Up, 230.0, 230.0);
    };
    let recolored = ColorRgba8 {
        r: 123,
        ..style.solid_fill_color
    };
    for color in [
        recolored,
        ColorRgba8 {
            a: 160,
            ..recolored
        },
    ] {
        let previous = style.solid_fill_color;
        style.solid_fill_color = color;
        e.set_viewport_filter_style(v, style, FILTER_STYLE_PROPERTY_COLOR)
            .unwrap();
        click(&mut e);
        assert_eq!(e.model.auto_filter_fill(2).unwrap().0, id);
        assert_eq!(e.model.filter(id).unwrap().paint, MosaicPaint::solid(color));
        e.undo().unwrap();
        assert_eq!(
            e.model.filter(id).unwrap().paint,
            MosaicPaint::solid(previous)
        );
        e.redo().unwrap();
        assert_eq!(e.model.filter(id).unwrap().paint, MosaicPaint::solid(color));
    }
    click(&mut e);
    assert!(e.model.auto_filter_fill(2).is_none());
    e.undo().unwrap();
    assert_eq!(
        e.model.filter(id).unwrap().paint,
        MosaicPaint::solid(style.solid_fill_color)
    );
    e.set_viewport_filter_style(v, FilterStyle::default(), FILTER_STYLE_PROPERTY_TYPE)
        .unwrap();
    e.fill_auto_filter_category(v, "text").unwrap();
    assert_eq!(e.model.element_kind(id).unwrap(), ElementKind::AutoFilter);
    assert_eq!(e.model.filter(id).unwrap().paint, MosaicPaint::default());
    e.undo().unwrap();
    assert_eq!(
        e.model.filter(id).unwrap().paint,
        MosaicPaint::solid(style.solid_fill_color)
    );
    e.set_auto_filter_regions(v, None).unwrap();
    assert!(e.model.paint_order().is_empty());
}
