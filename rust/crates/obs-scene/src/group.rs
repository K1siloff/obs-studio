//! Groupes : grouper des éléments (`obs_scene_insert_group`), dissocier un
//! groupe (`obs_sceneitem_group_ungroup`), recalculer sa taille
//! (`resize_group`) et les copies « dégroupées » qu'OBS écrit avant chaque
//! groupe pour ses anciennes versions (`scene_save_item`).
//!
//! Les éléments d'un groupe ont leur position dans le repère du groupe ;
//! passer de l'un à l'autre suit `get_ungrouped_transform` et
//! `apply_group_transform`, avec les matrices 4×4 de libobs et l'ordre de
//! calcul de ses produits scalaires SSE (`vec4_dot`), pour retrouver les
//! mêmes nombres.

use crate::item::{SceneItem, pos_from_absolute, pos_to_absolute, size_from_absolute, size_to_absolute};
use crate::scene::{Canvas, Scene};
use crate::transform::Affine2;
use crate::types::{Alignment, BoundsType};
use obs_data::{Data, DataArray, Vec2};

/// Matrice 4×4 de libobs : lignes x, y, z, t, appliquée à des vecteurs ligne.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mat4([[f32; 4]; 4]);

/// `vec4_dot` : `(m1 + m3) + (m0 + m2)`, l'ordre des additions SSE.
fn dot(a: [f32; 4], b: [f32; 4]) -> f32 {
    let m = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    (m[1] + m[3]) + (m[0] + m[2])
}

/// `get_3x3_determinant`
fn det3(m: &[f32; 9]) -> f32 {
    (m[0] * ((m[4] * m[8]) - (m[7] * m[5]))) - (m[1] * ((m[3] * m[8]) - (m[6] * m[5])))
        + (m[2] * ((m[3] * m[7]) - (m[6] * m[4])))
}

impl Mat4 {
    fn from_affine(t: &Affine2) -> Self {
        Mat4([[t.a, t.b, 0.0, 0.0], [t.c, t.d, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [t.tx, t.ty, 0.0, 1.0]])
    }

    fn column(&self, k: usize) -> [f32; 4] {
        [self.0[0][k], self.0[1][k], self.0[2][k], self.0[3][k]]
    }

    /// `get_3x3_submatrix` : sans la ligne `i` ni la colonne `j`.
    fn sub3(&self, i: usize, j: usize) -> [f32; 9] {
        let mut out = [0.0; 9];
        let mut n = 0;
        for (ti, row) in self.0.iter().enumerate() {
            if ti == i {
                continue;
            }
            for (tj, v) in row.iter().enumerate() {
                if tj != j {
                    out[n] = *v;
                    n += 1;
                }
            }
        }
        out
    }

    /// `matrix4_determinant`
    fn determinant(&self) -> f32 {
        let mut result = 0.0f32;
        let mut sign = 1.0f32;
        for n in 0..4 {
            let det = det3(&self.sub3(0, n));
            result += self.0[0][n] * det * sign;
            sign = -sign;
        }
        result
    }

    /// `matrix4_inv` ; `None` pour une matrice presque singulière.
    fn inverse(&self) -> Option<Self> {
        let det = self.determinant();
        if f64::from(det).abs() < 0.0005 {
            return None;
        }
        // `dst[j][i]` : cofacteur (i, j) divisé par le déterminant.
        let out: [[f32; 4]; 4] = std::array::from_fn(|j| {
            std::array::from_fn(|i| {
                let sign = if (i + j) % 2 == 0 { 1.0f32 } else { -1.0 };
                det3(&self.sub3(i, j)) * sign / det
            })
        });
        Some(Mat4(out))
    }

    /// `transform_val` / `vec3_transform` d'un point du plan.
    fn apply(&self, x: f32, y: f32) -> Vec2 {
        let v = [x, y, 0.0, 1.0];
        Vec2::new(dot(self.column(0), v), dot(self.column(1), v))
    }

    /// Longueurs des lignes x et y de `diag(scale) × self` (sans
    /// translation), avec le signe de l'échelle : la part d'échelle du
    /// groupe reportée sur l'élément.
    fn scale_through(&self, scale: Vec2) -> Vec2 {
        let len = |s: f32, row: usize| {
            let r = [s * self.0[row][0], s * self.0[row][1], s * self.0[row][2], s * self.0[row][3]];
            let d = dot(r, r);
            if d > 0.0 { d.sqrt() } else { 0.0 }
        };
        let sign = |v: f32| if v > 0.0 { 1.0 } else { -1.0 };
        Vec2::new(len(scale.x, 0) * sign(scale.x), len(scale.y, 1) * sign(scale.y))
    }
}

fn nudged(item: &SceneItem) -> bool {
    !item.is_group && !item.in_group
}

/// Passe un élément à travers la transformation `m` (celle du groupe ou
/// son inverse) : position, échelle ; `canvas` : dimensions de l'élément
/// (`get_scene_dimensions`).
fn through(item: &SceneItem, m: &Mat4, canvas: Canvas) -> (Vec2, Vec2) {
    let scale_abs = size_to_absolute(item.scale, canvas, nudged(item));
    let pos_abs = pos_to_absolute(item.pos, canvas, nudged(item));
    let pos_abs = m.apply(pos_abs.x, pos_abs.y);
    let scale_abs = m.scale_through(scale_abs);
    (pos_from_absolute(pos_abs, canvas), size_from_absolute(scale_abs, canvas))
}

/// `get_ungrouped_transform` : position, échelle et rotation de l'élément
/// dans la scène qui contient le groupe.
fn ungrouped(group_draw: &Affine2, group_rot: f32, item: &SceneItem, canvas: Canvas) -> (Vec2, Vec2, f32) {
    let (pos, scale) = through(item, &Mat4::from_affine(group_draw), canvas);
    (pos, scale, item.rot + group_rot)
}

/// `remove_group_transform`
fn remove_group_transform(group_draw: &Affine2, group_rot: f32, item: &mut SceneItem, canvas: Canvas) {
    let (pos, scale, rot) = ungrouped(group_draw, group_rot, item, canvas);
    item.pos = pos;
    item.scale = scale;
    item.rot = rot;
}

/// `apply_group_transform`. libobs garde une matrice non initialisée si
/// celle du groupe n'est pas inversible ; ici l'élément reste tel quel.
fn apply_group_transform(group_draw: &Affine2, group_rot: f32, item: &mut SceneItem, canvas: Canvas) {
    if let Some(inv) = Mat4::from_affine(group_draw).inverse() {
        let (pos, scale) = through(item, &inv, canvas);
        item.pos = pos;
        item.scale = scale;
    }
    item.rot -= group_rot;
}

/// `resize_scene_base` puis `resize_group` : les éléments sont recalés sur
/// le coin haut gauche de leur ensemble, le groupe prend sa taille et se
/// déplace pour que rien ne bouge à l'écran. `size` donne la taille de la
/// source de chaque élément.
fn resize_group(
    group_item: &mut SceneItem,
    group_draw: &Affine2,
    parent_canvas: Canvas,
    group: &mut Scene,
    base: Canvas,
    size: &dyn Fn(&SceneItem) -> (u32, u32),
) {
    if group.items.is_empty() {
        group.custom_size = Some(Canvas::new(0, 0));
        return;
    }
    let (mut minv, mut maxv) = (Vec2::new(f32::INFINITY, f32::INFINITY), Vec2::new(-f32::INFINITY, -f32::INFINITY));
    for item in &group.items {
        let (w, h) = size(item);
        let frame = Mat4::from_affine(&item.transform(base, w, h).frame);
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let v = frame.apply(x, y);
            minv.x = if v.x < minv.x { v.x } else { minv.x };
            minv.y = if v.y < minv.y { v.y } else { minv.y };
            maxv.x = if v.x > maxv.x { v.x } else { maxv.x };
            maxv.y = if v.y > maxv.y { v.y } else { maxv.y };
        }
    }
    let minv_rel = size_from_absolute(minv, base);
    for item in &mut group.items {
        item.pos = Vec2::new(item.pos.x - minv_rel.x, item.pos.y - minv_rel.y);
    }
    let scale = Vec2::new(maxv.x - minv.x, maxv.y - minv.y);
    group.custom_size = Some(Canvas::new(scale.x.ceil() as u32, scale.y.ceil() as u32));

    if group_item.bounds_type == BoundsType::None {
        let a = group_item.align;
        let pick = |lo: f32, hi: f32, low: Alignment, high: Alignment| {
            if a.0 & low.0 != 0 {
                lo
            } else if a.0 & high.0 != 0 {
                hi
            } else {
                (hi - lo) * 0.5 + lo
            }
        };
        let x = pick(minv.x, maxv.x, Alignment::LEFT, Alignment::RIGHT);
        let y = pick(minv.y, maxv.y, Alignment::TOP, Alignment::BOTTOM);
        let new_pos = Mat4::from_affine(group_draw).apply(x, y);
        group_item.pos = pos_from_absolute(new_pos, parent_canvas);
    }
}

/// `obs_scene_insert_group` : range les éléments `ids` de `parent` dans un
/// nouveau groupe. `group_item` est l'élément neuf du groupe (valeurs
/// d'`obs_scene_add_internal`, numéro déjà pris) ; il se place juste
/// au-dessus du plus haut des éléments groupés. Rend le contenu du groupe,
/// ou `None` si un élément manque ou est lui-même un groupe.
pub fn insert_group(
    parent: &mut Scene,
    parent_canvas: Canvas,
    base: Canvas,
    ids: &[i64],
    mut group_item: SceneItem,
    size: &dyn Fn(&SceneItem) -> (u32, u32),
) -> Option<Scene> {
    let idx: Vec<usize> =
        parent.items.iter().enumerate().filter(|(_, i)| ids.contains(&i.id)).map(|(n, _)| n).collect();
    if idx.is_empty() || idx.len() != ids.len() || idx.iter().any(|&n| parent.items[n].is_group) {
        return None;
    }
    // Groupe neuf : taille nulle, sa transformation est celle-ci.
    let draw = group_item.transform(parent_canvas, 0, 0).draw;
    let rot = group_item.rot;
    let mut moved = Vec::with_capacity(idx.len());
    for &n in idx.iter().rev() {
        let mut item = parent.items.remove(n);
        remove_group_transform(&draw, rot, &mut item, parent_canvas);
        moved.push(item);
    }
    moved.reverse();
    let at = idx[idx.len() - 1] + 1 - idx.len();
    for item in &mut moved {
        item.in_group = true;
        apply_group_transform(&draw, rot, item, base);
    }
    let mut group = Scene {
        items: moved,
        id_counter: 0,
        custom_size: Some(Canvas::new(0, 0)),
        is_group: true,
        canvas_size: parent.canvas_size,
    };
    resize_group(&mut group_item, &draw, parent_canvas, &mut group, base, size);
    parent.items.insert(at, group_item);
    Some(group)
}

/// `obs_sceneitem_group_ungroup` : les éléments du groupe `group_id`
/// reviennent dans `parent` à sa place, avec de nouveaux numéros
/// (`duplicate_item_data` : tout est repris sauf `scale_ref`). Rend les
/// paires (ancien numéro, nouveau) pour les raccourcis.
pub fn ungroup(
    parent: &mut Scene,
    parent_canvas: Canvas,
    base: Canvas,
    group_id: i64,
    group: &Scene,
) -> Vec<(i64, i64)> {
    let Some(g) = parent.items.iter().position(|i| i.id == group_id && i.is_group) else { return Vec::new() };
    let size = group.size(base);
    let gi = &parent.items[g];
    let draw = gi.transform(parent_canvas, size.width, size.height).draw;
    let rot = gi.rot;
    let (w, h) = parent_canvas.size_f32();
    let mut ids = Vec::new();
    for (at, child) in (g + 1..).zip(group.items.iter()) {
        let mut item = child.clone();
        remove_group_transform(&draw, rot, &mut item, base);
        parent.id_counter += 1;
        ids.push((item.id, parent.id_counter));
        item.id = parent.id_counter;
        item.in_group = false;
        item.scale_ref = Vec2::new(w, h);
        item.group_backups.clear();
        parent.items.insert(at, item);
    }
    parent.items.remove(g);
    ids
}

/// Les copies « dégroupées » d'un groupe (`scene_save_item` avec
/// `backup_group`), dans l'ordre de ses éléments.
pub fn group_backups(group_item: &SceneItem, parent_canvas: Canvas, group: &Scene, base: Canvas) -> Vec<Data> {
    let size = group.size(base);
    let draw = group_item.transform(parent_canvas, size.width, size.height).draw;
    let mut out = DataArray::new();
    for child in &group.items {
        let mut copy = child.clone();
        let (pos, scale, rot) = ungrouped(&draw, group_item.rot, child, base);
        copy.pos = pos;
        copy.scale = scale;
        copy.rot = rot;
        copy.group_backups.clear();
        copy.save_into(&mut out, base);
    }
    out.into_iter()
        .map(|mut d| {
            d.set_bool("group_item_backup", true);
            d
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::ItemKind;

    const BASE: Canvas = Canvas { width: 1920, height: 1080 };

    fn new_item(id: i64, canvas: Canvas, is_group: bool) -> SceneItem {
        let mut item = SceneItem::from_data(&Data::new(), canvas, ItemKind { is_group, ..ItemKind::default() });
        item.id = id;
        item.visible = true;
        let (w, h) = canvas.size_f32();
        item.scale_ref = Vec2::new(w, h);
        item
    }

    fn placed(id: i64, x: f32, y: f32) -> SceneItem {
        let mut i = new_item(id, BASE, false);
        i.pos = pos_from_absolute(Vec2::new(x, y), BASE);
        i
    }

    #[test]
    fn inverse_comme_libobs() {
        let t = Affine2 { a: 2.0, b: 0.0, c: 0.0, d: 4.0, tx: 10.0, ty: -6.0 };
        let inv = Mat4::from_affine(&t).inverse().unwrap();
        let p = inv.apply(30.0, 18.0);
        assert_eq!(p, Vec2::new(10.0, 6.0));
        let flat = Affine2 { a: 0.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };
        assert!(Mat4::from_affine(&flat).inverse().is_none());
    }

    #[test]
    fn grouper_puis_dissocier() {
        let mut scene = Scene { id_counter: 3, ..Scene::default() };
        scene.items = vec![placed(1, 100.0, 50.0), placed(2, 400.0, 300.0), placed(3, 10.0, 10.0)];
        let sizes = |i: &SceneItem| if i.id == 1 { (200, 100) } else { (300, 150) };
        scene.id_counter += 1;
        let gi = new_item(scene.id_counter, BASE, true);
        let group = insert_group(&mut scene, BASE, BASE, &[1, 2], gi, &sizes).unwrap();
        // Le groupe prend la place du plus haut des éléments groupés.
        assert_eq!(scene.items.iter().map(|i| i.id).collect::<Vec<_>>(), [4, 3]);
        // Ensemble : de (100, 50) à (700, 450).
        assert_eq!(group.custom_size, Some(Canvas::new(600, 400)));
        let g = &scene.items[0];
        assert_eq!(g.absolute_pos(BASE), Vec2::new(100.0, 50.0));
        // Dans le groupe, les éléments partent de son coin.
        assert_eq!(group.items[0].absolute_pos(BASE), Vec2::new(0.0, 0.0));
        assert_eq!(group.items[1].absolute_pos(BASE), Vec2::new(300.0, 250.0));
        assert!(group.items.iter().all(|i| i.in_group));

        // Copies dégroupées : à leur place dans la scène.
        let backups = group_backups(g, BASE, &group, BASE);
        assert_eq!(backups.len(), 2);
        assert!(backups[0].get_bool("group_item_backup"));
        assert_eq!(backups[1].get_vec2("pos"), Some(Vec2::new(400.0, 300.0)));

        // Dissocier : retour à la même place, numéros neufs.
        let ids = ungroup(&mut scene, BASE, BASE, 4, &group);
        assert_eq!(ids, [(1, 5), (2, 6)]);
        assert_eq!(scene.items.iter().map(|i| i.id).collect::<Vec<_>>(), [5, 6, 3]);
        assert_eq!(scene.items[0].absolute_pos(BASE), Vec2::new(100.0, 50.0));
        assert_eq!(scene.items[1].absolute_pos(BASE), Vec2::new(400.0, 300.0));
        assert!(!scene.items[0].in_group);
    }

    #[test]
    fn groupe_tourne_et_agrandi() {
        let mut scene = Scene { items: vec![placed(1, 500.0, 200.0)], id_counter: 2, ..Scene::default() };
        let sizes = |_: &SceneItem| (100, 100);
        let group = insert_group(&mut scene, BASE, BASE, &[1], new_item(2, BASE, true), &sizes).unwrap();
        // Le groupe tourne de 90° et double : l'élément dissocié suit.
        let g = &mut scene.items[0];
        g.rot = 90.0;
        g.scale = Vec2::new(2.0, 2.0);
        ungroup(&mut scene, BASE, BASE, 2, &group);
        let item = &scene.items[0];
        assert_eq!(item.rot, 90.0);
        assert!((item.scale.x - 2.0).abs() < 1e-5 && (item.scale.y - 2.0).abs() < 1e-5, "{:?}", item.scale);
        assert_eq!(item.absolute_pos(BASE), Vec2::new(500.0, 200.0));
    }
}
