use std::sync::Arc;

use super::{Engine, MutationResult};
use crate::history::{HostImageEdit, OrientationStep};
use snow_draw_engine_core::{DrawRect, ErrorCode};
use snow_draw_engine_document::{CanvasAxes, DocumentDelta, DocumentRevision, ElementId};
use snow_draw_engine_model::DocumentModel;
use snow_draw_engine_scene::SceneContent;

#[derive(Clone, Copy)]
enum Action {
    Commit(u64),
    Travel { redo: bool },
}

/// Independent of the runtime. The owner can replace or close the document
/// while a worker builds the spatial indexes and render geometry.
#[derive(Clone)]
pub struct HostOrientationRequest {
    step: OrientationStep,
    action: Action,
    source: (u64, DocumentRevision),
    generation: u64,
    next_id: ElementId,
}

pub struct PreparedHostOrientation {
    request: HostOrientationRequest,
    model: DocumentModel,
    scene: SceneContent,
}

impl HostOrientationRequest {
    pub fn prepare(&self) -> Result<PreparedHostOrientation, ErrorCode> {
        let axes = match self.action {
            Action::Travel { redo: false } => self.step.before,
            _ => self.step.after,
        };
        let model = DocumentModel::oriented_snapshot(
            &self.step.baseline,
            axes,
            self.step.bounds,
            self.source.1,
            self.next_id,
        )?;
        Ok(PreparedHostOrientation {
            request: self.clone(),
            scene: SceneContent::build(&model),
            model,
        })
    }
}

impl Engine {
    pub fn request_host_orientation(
        &self,
        state: u64,
        axes: CanvasAxes,
        bounds: DrawRect,
    ) -> Result<HostOrientationRequest, ErrorCode> {
        if state == 0 || state == self.history.host_state() || axes.is_identity() {
            return Err(ErrorCode::InvalidArgument);
        }
        axes.anchored(bounds)?;
        let (baseline, bounds, before) = match self.history.orientation(false) {
            Some(previous) => (
                Arc::clone(&previous.baseline),
                previous.bounds,
                previous.after,
            ),
            None => (
                self.model.document_snapshot(),
                bounds,
                CanvasAxes::default(),
            ),
        };
        let step = OrientationStep {
            baseline,
            bounds,
            before,
            after: before.then(axes),
        };
        Ok(self.orientation_request(step, Action::Commit(state)))
    }

    pub fn request_orientation_history(
        &self,
        redo: bool,
        destination: u64,
    ) -> Result<HostOrientationRequest, ErrorCode> {
        if self.history.next_host_state(redo) != destination {
            return Err(ErrorCode::InvalidState);
        }
        let step = self
            .history
            .orientation(redo)
            .ok_or(ErrorCode::InvalidState)?;
        Ok(self.orientation_request(step.clone(), Action::Travel { redo }))
    }

    fn orientation_request(&self, step: OrientationStep, action: Action) -> HostOrientationRequest {
        HostOrientationRequest {
            step,
            action,
            source: self.model.query_cache_key(),
            generation: self.history.mutation_generation(),
            next_id: self.model.peek_next_element_id(),
        }
    }

    pub fn apply_host_orientation(
        &mut self,
        prepared: PreparedHostOrientation,
    ) -> Result<MutationResult, ErrorCode> {
        let PreparedHostOrientation {
            request,
            model,
            scene,
        } = prepared;
        if request.source != self.model.query_cache_key()
            || request.generation != self.history.mutation_generation()
            || request.next_id != self.model.peek_next_element_id()
        {
            return Err(ErrorCode::StaleRevision);
        }
        let snapshot = match request.action {
            Action::Commit(state) => {
                let snapshot = self.capture_session_snapshot();
                self.history.push_host_image_edit(
                    state,
                    snapshot.clone(),
                    HostImageEdit::Orientation(request.step),
                );
                snapshot
            }
            Action::Travel { redo } => self.history.finish_orientation(redo),
        };

        self.model = model;
        self.scene_cache.install(&self.model, scene);
        self.speech_bubble_layout_origin = None;
        self.editor.reset_magnifier_wheel_input();
        // Only label owners have cached text measurements. There is no need to
        // build an element delta (and recompute all bounds) for the entire scene.
        let labels = DocumentDelta {
            touched: self
                .model
                .arrow_label_bindings()
                .iter()
                .map(|&(id, _)| id)
                .collect(),
            ..Default::default()
        };
        self.editor
            .sync_arrow_text_cache_after_document_change(&self.model, &labels);
        self.editor
            .sync_after_document_change(&self.model, &snapshot);
        #[cfg(feature = "retained")]
        self.invalidate_retained_viewports();
        Ok(self.refresh_all_viewports().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_orientation_shares_geometry_and_restores_fractional_axes() {
        let mut engine = Engine::default();
        engine.apply_annotation_json(br#"{"version":1,"operations":[{"type":"rectangle","bounds":[10.1,12.1,20,20]},{"type":"freehand","points":[[15.1,3],[20,8],[41,13]]}]}"#).unwrap();
        let original = engine.document_checkpoint().unwrap();
        let bounds = DrawRect::new(-3.7, 11.1, 30.9, 61.2);
        let right = CanvasAxes::from_quarter_turns(1, false);
        let mut states = vec![original.clone()];
        let mut baseline = None;
        for token in 1..=8 {
            let request = engine
                .request_host_orientation(token, right, bounds)
                .unwrap();
            let start = baseline.get_or_insert_with(|| request.step.baseline.clone());
            assert!(Arc::ptr_eq(start, &request.step.baseline));
            let prepared = std::thread::spawn(move || request.prepare())
                .join()
                .unwrap()
                .unwrap();
            engine.apply_host_orientation(prepared).unwrap();
            states.push(engine.document_checkpoint().unwrap());
            assert_eq!(states[token as usize], states[token as usize % 4]);
        }
        assert_eq!(engine.document_checkpoint().unwrap(), original);
        for token in (0..8).rev() {
            let undo = engine.request_orientation_history(false, token).unwrap();
            engine
                .apply_host_orientation(undo.prepare().unwrap())
                .unwrap();
            assert_eq!(
                engine.document_checkpoint().unwrap(),
                states[token as usize]
            );
        }
        for token in 1..=8 {
            let redo = engine.request_orientation_history(true, token).unwrap();
            engine
                .apply_host_orientation(redo.prepare().unwrap())
                .unwrap();
            assert_eq!(
                engine.document_checkpoint().unwrap(),
                states[token as usize]
            );
        }
    }

    #[test]
    fn host_orientation_rejects_stale_and_cross_runtime_work() {
        let mut engine = Engine::default();
        let request = engine
            .request_host_orientation(
                1,
                CanvasAxes::from_quarter_turns(1, false),
                DrawRect::new(0.0, 0.0, 1.0, 2.0),
            )
            .unwrap();
        let mut other = Engine::default();
        assert_eq!(
            other.apply_host_orientation(request.prepare().unwrap()),
            Err(ErrorCode::StaleRevision)
        );
        engine
            .apply_host_orientation(request.prepare().unwrap())
            .unwrap();
        assert_eq!(
            engine.apply_host_orientation(request.prepare().unwrap()),
            Err(ErrorCode::StaleRevision)
        );
        assert!(engine.request_orientation_history(false, 1).is_err());
        let undo = engine.request_orientation_history(false, 0).unwrap();
        engine
            .apply_annotation_json(
                br#"{"version":1,"operations":[{"type":"rectangle","bounds":[0,0,2,2]}]}"#,
            )
            .unwrap();
        assert_eq!(
            engine.apply_host_orientation(undo.prepare().unwrap()),
            Err(ErrorCode::StaleRevision)
        );
        engine.undo().unwrap();
        let next = engine.model.peek_next_element_id();
        let undo = engine.request_orientation_history(false, 0).unwrap();
        engine
            .apply_host_orientation(undo.prepare().unwrap())
            .unwrap();
        assert_eq!(engine.model.peek_next_element_id(), next);
        let redo = engine.request_orientation_history(true, 1).unwrap();
        engine
            .apply_host_orientation(redo.prepare().unwrap())
            .unwrap();
        engine.redo().unwrap();
        assert_eq!(engine.model.paint_order().len(), 1);
    }
}
