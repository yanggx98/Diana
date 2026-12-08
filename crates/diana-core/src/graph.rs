//! UI-free note link graph builder and deterministic force-directed layout.
//!
//! Supports both local ego-graphs (1-hop / 2-hop around the open note) and vault-wide global
//! graphs, with optional broken-link ghost nodes, orphan filtering, and title search.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
};

use crate::{link::BacklinkIndex, vault::Note};

/// Scope of the link graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphMode {
    /// Ego-graph centered on `center`, expanding `depth` hops along both incoming and outgoing
    /// links.
    Local { center: PathBuf, depth: usize },
    /// Entire vault graph.
    Global,
}

/// Options controlling which nodes and edges appear in a [`LinkGraph`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphOptions {
    pub mode: GraphMode,
    /// Include notes with zero links in Global mode.
    pub show_orphans: bool,
    /// Include ghost nodes for broken (missing `.md`) link targets.
    pub show_broken: bool,
    /// Optional case-insensitive substring filter on node titles.
    pub filter: String,
}

impl Default for GraphOptions {
    fn default() -> Self {
        Self {
            mode: GraphMode::Global,
            show_orphans: true,
            show_broken: true,
            filter: String::new(),
        }
    }
}

/// One node in the laid-out link graph.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphNode {
    pub id: usize,
    pub path: PathBuf,
    pub title: String,
    pub in_degree: usize,
    pub out_degree: usize,
    /// `false` for broken (missing) link target ghost nodes.
    pub exists: bool,
    pub is_center: bool,
    /// Logical 2D coordinates centered around `(0.0, 0.0)`.
    pub x: f32,
    pub y: f32,
}

impl GraphNode {
    /// Total number of incident edges (incoming + outgoing).
    pub fn degree(&self) -> usize {
        self.in_degree + self.out_degree
    }
}

/// A directed link edge from `from` to `to` (indexes into [`LinkGraph::nodes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GraphEdge {
    pub from: usize,
    pub to: usize,
}

/// A laid-out note relationship graph ready to be painted by any UI.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

fn path_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn title_for_missing(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

impl LinkGraph {
    /// Builds and lays out a [`LinkGraph`] from `index` and the vault's `notes`.
    pub fn build(index: &BacklinkIndex, notes: &[Note], options: &GraphOptions) -> Self {
        // 1. Collect full vault node table and directed edges.
        let mut key_to_raw: HashMap<String, usize> = HashMap::new();
        struct RawNode {
            path: PathBuf,
            title: String,
            exists: bool,
        }
        let mut raw_nodes: Vec<RawNode> = Vec::with_capacity(notes.len());
        for note in notes {
            let key = path_key(&note.path);
            if key_to_raw.contains_key(&key) {
                continue;
            }
            let id = raw_nodes.len();
            key_to_raw.insert(key, id);
            raw_nodes.push(RawNode {
                path: note.path.clone(),
                title: note.title.clone(),
                exists: true,
            });
        }

        let mut raw_edges: Vec<(usize, usize)> = Vec::new();
        let mut seen_edges: HashSet<(usize, usize)> = HashSet::new();
        for note in notes {
            let Some(&from_id) = key_to_raw.get(&path_key(&note.path)) else {
                continue;
            };
            for out in index.outgoing_from(&note.path) {
                let target_key = path_key(&out.target);
                let to_id = if let Some(&existing) = key_to_raw.get(&target_key) {
                    existing
                } else if options.show_broken {
                    let id = raw_nodes.len();
                    key_to_raw.insert(target_key, id);
                    raw_nodes.push(RawNode {
                        title: title_for_missing(&out.target),
                        path: out.target,
                        exists: false,
                    });
                    id
                } else {
                    continue;
                };
                if from_id != to_id && seen_edges.insert((from_id, to_id)) {
                    raw_edges.push((from_id, to_id));
                }
            }
        }

        // 2. Determine which raw nodes are kept based on mode, orphans, and search filter.
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); raw_nodes.len()];
        for &(a, b) in &raw_edges {
            adj[a].push(b);
            adj[b].push(a);
        }

        let center_raw: Option<usize> = match &options.mode {
            GraphMode::Local { center, .. } => key_to_raw.get(&path_key(center)).copied(),
            GraphMode::Global => None,
        };

        let mut kept: HashSet<usize> = match &options.mode {
            GraphMode::Local { depth, .. } => {
                let mut visited = HashSet::new();
                if let Some(start) = center_raw {
                    let mut queue = VecDeque::new();
                    visited.insert(start);
                    queue.push_back((start, 0usize));
                    while let Some((u, d)) = queue.pop_front() {
                        if d >= *depth {
                            continue;
                        }
                        for &v in &adj[u] {
                            if visited.insert(v) {
                                queue.push_back((v, d + 1));
                            }
                        }
                    }
                }
                visited
            }
            GraphMode::Global => (0..raw_nodes.len())
                .filter(|&id| options.show_orphans || !adj[id].is_empty())
                .collect(),
        };

        let filter = options.filter.trim().to_lowercase();
        if !filter.is_empty() {
            let matched: HashSet<usize> = kept
                .iter()
                .copied()
                .filter(|&id| raw_nodes[id].title.to_lowercase().contains(&filter))
                .collect();
            kept = matched;
        }

        // 3. Remap to compact node IDs (sorted by title for deterministic layout).
        let mut kept_list: Vec<usize> = kept.into_iter().collect();
        kept_list.sort_by(|&a, &b| {
            let ac = Some(a) == center_raw;
            let bc = Some(b) == center_raw;
            bc.cmp(&ac)
                .then_with(|| raw_nodes[a].title.cmp(&raw_nodes[b].title))
                .then_with(|| raw_nodes[a].path.cmp(&raw_nodes[b].path))
        });

        let mut raw_to_new: HashMap<usize, usize> = HashMap::with_capacity(kept_list.len());
        let mut nodes: Vec<GraphNode> = Vec::with_capacity(kept_list.len());
        for (new_id, &raw_id) in kept_list.iter().enumerate() {
            raw_to_new.insert(raw_id, new_id);
            let raw = &raw_nodes[raw_id];
            nodes.push(GraphNode {
                id: new_id,
                path: raw.path.clone(),
                title: raw.title.clone(),
                in_degree: 0,
                out_degree: 0,
                exists: raw.exists,
                is_center: Some(raw_id) == center_raw,
                x: 0.0,
                y: 0.0,
            });
        }

        let mut edges: Vec<GraphEdge> = Vec::new();
        for &(a, b) in &raw_edges {
            if let (Some(&from), Some(&to)) = (raw_to_new.get(&a), raw_to_new.get(&b)) {
                nodes[from].out_degree += 1;
                nodes[to].in_degree += 1;
                edges.push(GraphEdge { from, to });
            }
        }

        layout_nodes(&mut nodes, &edges);
        Self { nodes, edges }
    }

    /// Returns the set of node IDs directly connected to `node_id` (incoming or outgoing).
    pub fn neighbors(&self, node_id: usize) -> HashSet<usize> {
        let mut out = HashSet::new();
        for e in &self.edges {
            if e.from == node_id {
                out.insert(e.to);
            } else if e.to == node_id {
                out.insert(e.from);
            }
        }
        out
    }
}

/// Deterministic Fruchterman-Reingold force-directed layout centered around `(0.0, 0.0)`.
fn layout_nodes(nodes: &mut [GraphNode], edges: &[GraphEdge]) {
    let n = nodes.len();
    if n == 0 {
        return;
    }
    if n == 1 {
        nodes[0].x = 0.0;
        nodes[0].y = 0.0;
        return;
    }

    // Golden-angle spiral initial placement (fully deterministic, no RNG needed).
    let golden_angle: f32 = 2.399_963_2;
    let spacing = 68.0_f32;
    for (i, node) in nodes.iter_mut().enumerate() {
        if node.is_center {
            node.x = 0.0;
            node.y = 0.0;
        } else {
            let idx = (i + 1) as f32;
            let r = spacing * idx.sqrt();
            let theta = idx * golden_angle;
            node.x = r * theta.cos();
            node.y = r * theta.sin();
        }
    }

    let k = 88.0_f32;
    let k2 = k * k;
    let iterations = if n > 250 { 45 } else { 90 };
    let mut temp = 140.0_f32;
    let cooling = temp / (iterations as f32 + 1.0);
    let mut disp: Vec<(f32, f32)> = vec![(0.0, 0.0); n];

    for _ in 0..iterations {
        disp.fill((0.0, 0.0));

        // Pairwise repulsion.
        for i in 0..n {
            for j in (i + 1)..n {
                let dx = nodes[i].x - nodes[j].x;
                let dy = nodes[i].y - nodes[j].y;
                let dist_sq = dx * dx + dy * dy + 0.01;
                let dist = dist_sq.sqrt();
                let force = k2 / dist;
                let fx = (dx / dist) * force;
                let fy = (dy / dist) * force;
                disp[i].0 += fx;
                disp[i].1 += fy;
                disp[j].0 -= fx;
                disp[j].1 -= fy;
            }
        }

        // Edge attraction.
        for e in edges {
            let dx = nodes[e.from].x - nodes[e.to].x;
            let dy = nodes[e.from].y - nodes[e.to].y;
            let dist = (dx * dx + dy * dy + 0.01).sqrt();
            let force = (dist * dist) / k;
            let fx = (dx / dist) * force;
            let fy = (dy / dist) * force;
            disp[e.from].0 -= fx;
            disp[e.from].1 -= fy;
            disp[e.to].0 += fx;
            disp[e.to].1 += fy;
        }

        // Gentle center gravity + temperature clamping.
        for i in 0..n {
            if nodes[i].is_center {
                nodes[i].x *= 0.2;
                nodes[i].y *= 0.2;
                continue;
            }
            disp[i].0 -= nodes[i].x * 0.06;
            disp[i].1 -= nodes[i].y * 0.06;
            let mag = (disp[i].0 * disp[i].0 + disp[i].1 * disp[i].1).sqrt();
            if mag > 0.001 {
                let step = mag.min(temp);
                nodes[i].x += (disp[i].0 / mag) * step;
                nodes[i].y += (disp[i].1 / mag) * step;
            }
        }
        temp = (temp - cooling).max(2.0);
    }

    // Re-center graph around the origin (or keep center node at origin in local mode).
    let (cx, cy) = if let Some(center) = nodes.iter().find(|n| n.is_center) {
        (center.x, center.y)
    } else {
        let sum_x: f32 = nodes.iter().map(|n| n.x).sum();
        let sum_y: f32 = nodes.iter().map(|n| n.y).sum();
        (sum_x / n as f32, sum_y / n as f32)
    };
    for node in nodes.iter_mut() {
        node.x -= cx;
        node.y -= cy;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(path: &str, title: &str) -> Note {
        Note {
            path: PathBuf::from(path),
            title: title.to_owned(),
        }
    }

    #[test]
    fn builds_global_and_local_graphs_with_orphans_and_broken_links() {
        let root = Path::new("/v");
        let a = note("/v/a.md", "Alpha");
        let b = note("/v/b.md", "Beta");
        let c = note("/v/c.md", "Gamma");
        let d = note("/v/d.md", "Orphan");
        let notes = vec![a.clone(), b.clone(), c.clone(), d.clone()];

        let mut idx = BacklinkIndex::default();
        idx.set(
            root,
            a.path.clone(),
            "See [B](b.md) and [Missing](ghost.md)",
        );
        idx.set(root, b.path.clone(), "See [C](c.md)");
        idx.set(root, c.path.clone(), "");
        idx.set(root, d.path.clone(), "");

        // Global with orphans and broken links
        let global = LinkGraph::build(&idx, &notes, &GraphOptions::default());
        assert_eq!(global.nodes.len(), 5); // a, b, c, d, ghost
        assert_eq!(global.edges.len(), 3);
        assert!(global.nodes.iter().any(|n| !n.exists && n.title == "ghost"));

        // Global without orphans or broken links
        let compact = LinkGraph::build(
            &idx,
            &notes,
            &GraphOptions {
                mode: GraphMode::Global,
                show_orphans: false,
                show_broken: false,
                filter: String::new(),
            },
        );
        assert_eq!(compact.nodes.len(), 3); // a, b, c
        assert_eq!(compact.edges.len(), 2);

        // Local 1-hop around Alpha: Alpha, Beta, ghost (not Gamma or Orphan)
        let local1 = LinkGraph::build(
            &idx,
            &notes,
            &GraphOptions {
                mode: GraphMode::Local {
                    center: a.path.clone(),
                    depth: 1,
                },
                show_orphans: true,
                show_broken: true,
                filter: String::new(),
            },
        );
        assert_eq!(local1.nodes.len(), 3);
        assert!(local1.nodes[0].is_center);
        assert_eq!(local1.nodes[0].x, 0.0);
        assert_eq!(local1.nodes[0].y, 0.0);

        // Local 2-hop around Alpha reaches Gamma too
        let local2 = LinkGraph::build(
            &idx,
            &notes,
            &GraphOptions {
                mode: GraphMode::Local {
                    center: a.path.clone(),
                    depth: 2,
                },
                show_orphans: true,
                show_broken: false,
                filter: String::new(),
            },
        );
        assert_eq!(local2.nodes.len(), 3); // Alpha, Beta, Gamma
        assert!(
            local2
                .nodes
                .iter()
                .all(|n| n.x.is_finite() && n.y.is_finite())
        );
    }
}
