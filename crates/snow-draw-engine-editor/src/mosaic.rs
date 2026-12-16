//! Mosaic creation defaults and property-masked edits for both mask geometries.
use crate::{
    ActiveTool, ApplyTransactionCommand, Editor, EditorCommand,
    FILTER_STYLE_MIXED_CONTAINS_BOTH_FILTERS, FILTER_STYLE_MIXED_CONTAINS_SOLID_FILL,
    FILTER_STYLE_PROPERTY_COLOR, FILTER_STYLE_PROPERTY_OPACITY, FILTER_STYLE_PROPERTY_STRENGTH,
    FILTER_STYLE_PROPERTY_STROKE_WIDTH, FILTER_STYLE_PROPERTY_TYPE, FilterStyle,
};
use snow_draw_engine_core::ErrorCode;
use snow_draw_engine_document::{
    CanvasFilterType, ElementData, FilterData, MosaicPaint, PenFilterData, Transaction,
};
use snow_draw_engine_model::DocumentModel;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Rectangle,
    Pen,
}

impl FilterStyle {
    fn validate_patch(self, properties: u32) -> Result<(), ErrorCode> {
        if self.filter_type == CanvasFilterType::RestoreBackground
            || properties & !crate::FILTER_STYLE_PROPERTY_ALL != 0
            || !(0.0..=1.0).contains(&self.opacity)
            || (properties & FILTER_STYLE_PROPERTY_STROKE_WIDTH != 0
                && !(1.0..=72.0).contains(&self.stroke_width))
        {
            return Err(ErrorCode::InvalidArgument);
        }
        Ok(())
    }

    fn patched(mut self, patch: Self, properties: u32) -> Self {
        if properties & FILTER_STYLE_PROPERTY_TYPE != 0 {
            self.solid_fill = patch.solid_fill;
            self.filter_type = patch.filter_type;
        }
        if properties & FILTER_STYLE_PROPERTY_COLOR != 0 {
            self.solid_fill_color = patch.solid_fill_color;
        }
        if properties & FILTER_STYLE_PROPERTY_STRENGTH != 0 {
            self.strength = patch.strength;
        }
        if properties & FILTER_STYLE_PROPERTY_OPACITY != 0 {
            self.opacity = patch.opacity;
        }
        if properties & FILTER_STYLE_PROPERTY_STROKE_WIDTH != 0 {
            self.stroke_width = patch.stroke_width;
        }
        self.normalized()
    }
}

impl Editor {
    fn mosaic_style(&self, data: &ElementData) -> Option<(Family, FilterStyle)> {
        // A switch of mode picks up the shared inactive preference. A selection
        // never changes the defaults until a property is explicitly edited.
        let (family, paint, opacity, width, mut style) = match data {
            ElementData::Filter(f) if f.auto_region_id.is_none() && !f.paint.is_restore() => (
                Family::Rectangle,
                f.paint,
                f.opacity,
                2.0,
                self.state.default_filter,
            ),
            ElementData::PenFilter(f) if !f.paint.is_restore() => (
                Family::Pen,
                f.paint,
                f.opacity,
                f.stroke_width,
                self.state.default_pen_filter,
            ),
            _ => return None,
        };
        style.opacity = opacity;
        style.stroke_width = width;
        match paint {
            MosaicPaint::Effect {
                filter_type,
                strength,
            } => {
                style.solid_fill = false;
                style.filter_type = filter_type;
                style.strength = strength;
            }
            MosaicPaint::Solid { solid_fill_color } => {
                style.solid_fill = true;
                style.filter_type = CanvasFilterType::Mosaic;
                style.solid_fill_color = solid_fill_color;
            }
        }
        Some((family, style))
    }

    pub(crate) fn selected_mosaic(
        &self,
        document: &DocumentModel,
    ) -> Option<(Family, FilterStyle)> {
        let member = |id| self.mosaic_style(&document.element(id).ok()?.data);
        self.state.selection.primary.and_then(member).or_else(|| {
            self.state
                .selection
                .ids
                .iter()
                .copied()
                .filter_map(member)
                .min_by_key(|(family, _)| *family != Family::Pen)
        })
    }

    pub fn filter_style(&self, document: &DocumentModel) -> FilterStyle {
        if let Some((_, style)) = self.selected_mosaic(document) {
            return style;
        }
        if self.active_tool() == ActiveTool::PenFilter {
            return self.state.default_pen_filter;
        }
        let mut style = self.state.default_filter;
        if self.active_tool() == ActiveTool::AutoFilter
            && style.filter_type == CanvasFilterType::SmartErase
        {
            style.filter_type = CanvasFilterType::Mosaic;
        }
        style
    }

    pub fn filter_style_mixed(&self, document: &DocumentModel) -> u32 {
        let mut mixed = 0;
        let mut first = None;
        let mut first_color = None;
        for &id in &self.state.selection.ids {
            let Ok(element) = document.element(id) else {
                continue;
            };
            let Some((family, style)) = self.mosaic_style(&element.data) else {
                continue;
            };
            let pen = family == Family::Pen;
            if style.solid_fill {
                mixed |= FILTER_STYLE_MIXED_CONTAINS_SOLID_FILL;
                if *first_color.get_or_insert(style.solid_fill_color) != style.solid_fill_color {
                    mixed |= FILTER_STYLE_PROPERTY_COLOR;
                }
            }
            if style.filter_type == CanvasFilterType::SmartErase {
                mixed |= crate::FILTER_STYLE_MIXED_CONTAINS_SMART_ERASE;
            }
            let (base, base_pen) = *first.get_or_insert((style, pen));
            if pen != base_pen {
                mixed |= FILTER_STYLE_MIXED_CONTAINS_BOTH_FILTERS;
            }
            if style.solid_fill != base.solid_fill || style.filter_type != base.filter_type {
                mixed |= FILTER_STYLE_PROPERTY_TYPE;
            }
            if (style.strength - base.strength).abs() > f64::EPSILON {
                mixed |= FILTER_STYLE_PROPERTY_STRENGTH;
            }
            if (style.opacity - base.opacity).abs() > f64::EPSILON {
                mixed |= FILTER_STYLE_PROPERTY_OPACITY;
            }
            if pen != base_pen || (style.stroke_width - base.stroke_width).abs() > f64::EPSILON {
                mixed |= FILTER_STYLE_PROPERTY_STROKE_WIDTH;
            }
        }
        mixed
    }

    pub fn set_filter_creation_style(
        &mut self,
        style: FilterStyle,
        properties: u32,
        tool: ActiveTool,
    ) -> Result<(), ErrorCode> {
        style.validate_patch(properties)?;
        let shared = properties & (FILTER_STYLE_PROPERTY_STRENGTH | FILTER_STYLE_PROPERTY_COLOR);
        let (rect, pen) = match tool {
            ActiveTool::RectangleFilter => (properties, shared),
            ActiveTool::PenFilter => (shared, properties),
            _ => return Err(ErrorCode::InvalidArgument),
        };
        let previous = self.state.default_filter;
        self.state.default_filter = previous.patched(style, rect);
        self.state.default_pen_filter = self.state.default_pen_filter.patched(style, pen);
        if self.active_tool() == ActiveTool::AutoFilter
            && previous.paint() != self.state.default_filter.paint()
        {
            self.bump_overlay_state_revision();
        }
        if pen & FILTER_STYLE_PROPERTY_STROKE_WIDTH != 0 {
            self.update_solid_pen_width(self.state.default_pen_filter.stroke_width);
        }
        Ok(())
    }

    pub fn set_filter_style(
        &mut self,
        document: &DocumentModel,
        style: FilterStyle,
        properties: u32,
    ) -> Result<Option<EditorCommand>, ErrorCode> {
        style.validate_patch(properties)?;
        let mut transaction = Transaction::new("update filter style");
        let mut pen = false;
        let mut rectangle = false;
        for &id in &self.state.selection.ids {
            let current = &document.element(id)?.data;
            let Some((_, original)) = self.mosaic_style(current) else {
                continue;
            };
            let updated = original.patched(style, properties);
            let paint = updated.paint();
            let opacity = updated.opacity;
            match current {
                ElementData::Filter(f) => {
                    rectangle = true;
                    if f.paint != paint || f.opacity != opacity {
                        transaction.update_filter(
                            id,
                            FilterData {
                                paint,
                                opacity,
                                ..*f
                            },
                        );
                    }
                }
                ElementData::PenFilter(f) => {
                    pen = true;
                    let stroke_width = updated.stroke_width;
                    if f.paint != paint || f.opacity != opacity || f.stroke_width != stroke_width {
                        transaction.update_pen_filter(
                            id,
                            PenFilterData {
                                paint,
                                opacity,
                                stroke_width,
                                ..f.clone()
                            },
                        );
                    }
                }
                _ => unreachable!(),
            }
        }
        if !pen && !rectangle {
            let tool = if self.active_tool() == ActiveTool::PenFilter {
                ActiveTool::PenFilter
            } else {
                ActiveTool::RectangleFilter
            };
            self.set_filter_creation_style(style, properties, tool)?;
        }
        if pen {
            self.set_filter_creation_style(style, properties, ActiveTool::PenFilter)?;
        }
        if rectangle {
            self.set_filter_creation_style(
                style,
                properties & !FILTER_STYLE_PROPERTY_STROKE_WIDTH,
                ActiveTool::RectangleFilter,
            )?;
        }
        Ok((!transaction.is_empty())
            .then(|| EditorCommand::ApplyTransaction(ApplyTransactionCommand::new(transaction))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorCommand;
    use snow_draw_engine_core::{ColorRgba8, Point};
    use snow_draw_engine_document::{ElementMeta, Transaction};

    #[test]
    fn mixed_solid_fill_and_effect_selection_preserves_brush_transform() {
        let mut document = DocumentModel::new();
        let rect = document.allocate_element_id();
        let pen = document.allocate_element_id();
        let mut insert = Transaction::new("mixed mosaic selection");
        let color = ColorRgba8 {
            r: 104,
            g: 22,
            b: 82,
            a: 73,
        };
        insert.insert_filter(
            rect,
            ElementMeta::default(),
            FilterData {
                center: Point::new(35.0, 32.0),
                width: 60.0,
                height: 50.0,
                paint: MosaicPaint::solid(color),
                ..Default::default()
            },
        );
        let brush = PenFilterData {
            width: 12.0,
            height: 35.0,
            rotation: 0.37,
            stroke_width: 17.0,
            opacity: 0.8,
            points: vec![[0.0, 0.0], [1.0, 0.5], [0.0, 1.0], [0.0, 0.0]],
            ..Default::default()
        };
        insert.insert_pen_filter(pen, ElementMeta::default(), brush.clone());
        document.apply_transaction(insert).unwrap();
        let mut editor = Editor::new(Default::default()).unwrap();
        editor.set_selection_state(vec![rect, pen], Some(pen));
        let mixed = editor.filter_style_mixed(&document);
        assert_ne!(mixed & FILTER_STYLE_PROPERTY_TYPE, 0);
        assert_ne!(mixed & FILTER_STYLE_MIXED_CONTAINS_BOTH_FILTERS, 0);
        assert_ne!(mixed & FILTER_STYLE_MIXED_CONTAINS_SOLID_FILL, 0);
        let patch = |editor: &mut Editor, document: &mut DocumentModel, style, properties| {
            let Some(EditorCommand::ApplyTransaction(command)) = editor
                .set_filter_style(document, style, properties)
                .unwrap()
            else {
                panic!("expected a mosaic style edit")
            };
            document.apply_transaction(command.transaction).unwrap();
        };
        let mut style = FilterStyle {
            solid_fill: true,
            ..Default::default()
        };
        patch(
            &mut editor,
            &mut document,
            style,
            FILTER_STYLE_PROPERTY_TYPE,
        );
        let mixed = editor.filter_style_mixed(&document);
        assert_eq!(mixed & FILTER_STYLE_PROPERTY_TYPE, 0);
        assert_ne!(mixed & FILTER_STYLE_PROPERTY_COLOR, 0);
        assert_eq!(
            document.filter(rect).unwrap().paint,
            MosaicPaint::solid(color)
        );
        let stroke = document.pen_filter(pen).unwrap();
        assert_eq!(stroke.points, brush.points);
        assert_eq!(stroke.paint, MosaicPaint::solid(style.solid_fill_color));
        assert_eq!(stroke.rotation, brush.rotation);
        style.solid_fill_color = color;
        patch(
            &mut editor,
            &mut document,
            style,
            FILTER_STYLE_PROPERTY_COLOR,
        );
        assert_eq!(
            document.pen_filter(pen).unwrap().paint,
            MosaicPaint::solid(color)
        );
        assert_eq!(
            editor.filter_style_mixed(&document) & FILTER_STYLE_PROPERTY_COLOR,
            0
        );
        style.solid_fill = false;
        patch(
            &mut editor,
            &mut document,
            style,
            FILTER_STYLE_PROPERTY_TYPE,
        );
        assert_eq!(document.pen_filter(pen).unwrap(), &brush);
        assert!(document.filter(rect).is_ok());
    }
}
