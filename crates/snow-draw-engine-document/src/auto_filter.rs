use crate::{
    CanvasFilterType, Document, DocumentDelta, ElementData, ElementId, ElementKind, ElementMeta,
    FilterData, MosaicPaint, Operation, Transaction,
};
use serde::{Deserialize, Serialize};
use snow_draw_engine_core::{DrawRect, ErrorCode, Point};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoFilterRegion {
    pub id: u64,
    pub bounds: DrawRect,
    pub category: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoFilterRegionRecord {
    pub source_bounds: DrawRect,
    pub regions: Vec<AutoFilterRegion>,
}

impl AutoFilterRegionRecord {
    pub fn validate(&self) -> Result<(), ErrorCode> {
        self.validated_ids().map(drop)
    }

    fn validated_ids(&self) -> Result<HashSet<u64>, ErrorCode> {
        let valid = |r: DrawRect| {
            [r.min_x, r.min_y, r.max_x, r.max_y]
                .iter()
                .all(|v| v.is_finite())
                && r.width() > 0.0
                && r.height() > 0.0
        };
        if !valid(self.source_bounds) || self.regions.len() > 100_000 {
            return Err(ErrorCode::InvalidArgument);
        }
        let mut ids = HashSet::with_capacity(self.regions.len());
        if self.regions.iter().any(|r| {
            !valid(r.bounds) || !ids.insert(r.id) || r.category.is_empty() || r.category.len() > 128
        }) {
            return Err(ErrorCode::InvalidArgument);
        }
        Ok(ids)
    }

    pub fn region_at(&self, point: Point<f64>) -> Option<&AutoFilterRegion> {
        self.regions
            .iter()
            .filter(|r| {
                point.x >= r.bounds.min_x
                    && point.x < r.bounds.max_x
                    && point.y >= r.bounds.min_y
                    && point.y < r.bounds.max_y
            })
            .min_by(|a, b| {
                (a.bounds.width() * a.bounds.height())
                    .total_cmp(&(b.bounds.width() * b.bounds.height()))
                    .then(a.id.cmp(&b.id))
            })
    }
}

impl Document {
    pub fn auto_filter_regions(&self) -> Option<&AutoFilterRegionRecord> {
        self.auto_filter_regions.as_ref()
    }

    pub fn auto_filter_fill(&self, region: u64) -> Option<(ElementId, &FilterData)> {
        self.auto_fills()
            .find_map(|(key, fill)| (key == region).then_some(fill))
    }

    fn auto_fills(&self) -> impl Iterator<Item = (u64, (ElementId, &FilterData))> {
        self.paint_order.iter().filter_map(|&id| {
            let fill = self.filter(id).ok()?;
            Some((fill.auto_region_id?, (id, fill)))
        })
    }

    /// Index once per marquee or batch, keeping single-point lookups allocation-free.
    pub fn auto_filter_lookup<'a>(
        &'a self,
        count: usize,
    ) -> impl Fn(u64) -> Option<(ElementId, &'a FilterData)> {
        let index = (count > 1).then(|| self.auto_fills().collect::<HashMap<_, _>>());
        move |region| match &index {
            Some(fills) => fills.get(&region).copied(),
            None => self.auto_filter_fill(region),
        }
    }

    pub fn auto_filter_record_transaction(
        &self,
        record: Option<AutoFilterRegionRecord>,
    ) -> Result<Transaction, ErrorCode> {
        if let Some(value) = &record {
            value.validate()?;
        }
        let mut transaction = Transaction::new(if record.is_some() {
            "identify filter regions"
        } else {
            "reset filter regions"
        });
        for id in &self.paint_order {
            if self.element(*id)?.data.kind() == ElementKind::AutoFilter {
                transaction.remove_element(*id);
            }
        }
        transaction.push(Operation::UpdateAutoFilterRegions { record });
        Ok(transaction)
    }

    pub fn auto_filter_fill_transaction(
        &self,
        ids: &[u64],
        filter_type: CanvasFilterType,
        strength: f64,
        toggle: bool,
    ) -> Transaction {
        let requested: HashSet<_> = ids.iter().copied().collect();
        self.paint_regions_transaction(
            &requested,
            MosaicPaint::effect(filter_type, strength),
            toggle,
        )
    }

    pub fn paint_regions_transaction(
        &self,
        ids: &HashSet<u64>,
        paint: MosaicPaint,
        toggle: bool,
    ) -> Transaction {
        let mut transaction = Transaction::new("fill filter regions");
        let Some(record) = &self.auto_filter_regions else {
            return transaction;
        };
        if ids.is_empty() {
            return transaction;
        }
        let mut next = self.peek_next_element_id();
        let lookup = self.auto_filter_lookup(ids.len());
        for region in record.regions.iter().filter(|r| ids.contains(&r.id)) {
            if let Some((id, fill)) = lookup(region.id) {
                if fill.paint.matches_region(paint) {
                    if toggle {
                        transaction.remove_element(id);
                    }
                } else {
                    transaction.update_filter(id, FilterData { paint, ..*fill });
                }
            } else {
                transaction.insert_filter(
                    next,
                    ElementMeta::default(),
                    FilterData {
                        auto_region_id: Some(region.id),
                        center: region.bounds.center(),
                        width: region.bounds.width(),
                        height: region.bounds.height(),
                        paint,
                        ..FilterData::default()
                    },
                );
                next.index += 1;
            }
        }
        transaction
    }

    pub(crate) fn normalize_auto_filter_order(&mut self, changes: &mut DocumentDelta) {
        let mut fills: Vec<_> = self
            .paint_order
            .iter()
            .filter_map(|id| {
                self.filter(*id)
                    .ok()
                    .and_then(|f| f.auto_region_id.map(|region| (region, *id)))
            })
            .collect();
        let mut smart: Vec<_> = self
            .paint_order
            .iter()
            .copied()
            .filter(|id| self.element(*id).is_ok_and(|e| e.data.is_smart_erase()))
            .collect();
        smart.sort_by_key(|id| (id.index, id.generation));
        if fills.is_empty() && smart.is_empty() {
            return;
        }
        fills.sort_by_key(|(region, _)| *region);
        let ids: HashSet<_> = fills
            .iter()
            .map(|(_, id)| *id)
            .chain(smart.iter().copied())
            .collect();
        let order: Vec<_> = smart
            .into_iter()
            .chain(fills.into_iter().map(|(_, id)| id))
            .chain(
                self.paint_order
                    .iter()
                    .copied()
                    .filter(|id| !ids.contains(id)),
            )
            .collect();
        if self.paint_order != order {
            self.paint_order = order;
            self.invalidate_paint_ranks();
            changes.z_order_changed = true;
        }
    }

    pub(crate) fn validate_auto_filters(&self) -> Result<(), ErrorCode> {
        let mut available = self
            .auto_filter_regions
            .as_ref()
            .map(AutoFilterRegionRecord::validated_ids)
            .transpose()?
            .unwrap_or_default();
        for element in self.slots.iter().flatten() {
            if let ElementData::Filter(fill) = &element.data
                && let Some(region) = fill.auto_region_id
                && (fill.paint.is_smart_erase()
                    || fill.opacity != 1.0
                    || fill.rotation != 0.0
                    || !available.remove(&region))
            {
                return Err(ErrorCode::InvalidArgument);
            }
        }
        Ok(())
    }
}
