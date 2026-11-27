use super::*;
use std::collections::HashSet;

/// Distinct concrete forms in first-entry DFS order. A listed actor is an outcome
/// itself. Its inherited traits can also lead to choices in a leveled template.
pub fn outcomes(ix: &MergedIndex, root: u32) -> R<LootValues<u32>> {
    walk(ix, root, None)
}

/// Actors supplying one ACBS category, in first-entry DFS order. A broken template
/// branch reports an issue and falls back to the last readable actor on that branch.
pub fn actor_sources(ix: &MergedIndex, actor: u32, category: u16) -> R<LootValues<u32>> {
    if !category.is_power_of_two() || category > TemplateFlags::KEYWORDS {
        return Err(EsmError(format!(
            "expected one template category, got {category:#06x}"
        )));
    }
    walk(ix, actor, Some(category))
}

#[derive(Clone, Copy)]
enum Step {
    Visit {
        id: u32,
        nearest: Link,
        listed: bool,
    },
    Leave(u32),
}

fn walk(ix: &MergedIndex, root: u32, category: Option<u16>) -> R<LootValues<u32>> {
    let live = |id| ix.get(id).filter(|r| r.header.flags & REC_DELETED == 0);
    let root_tag = live(root).map(|r| &r.header.tag);
    if category.is_some() && root_tag != Some(b"NPC_") {
        return Err(EsmError(format!("{root:08X} is not a live actor")));
    }
    if category.is_none() && !matches!(root_tag, Some(b"LVLI" | b"LVLN")) {
        return Err(EsmError(format!("{root:08X} is not a live leveled list")));
    }
    let mut result = LootValues::default();
    let mut emitted = HashSet::new();
    let mut emit = |id| {
        if emitted.insert(id) {
            result.values.push(id);
        }
    };
    let mut stack = vec![Step::Visit {
        id: root,
        nearest: None,
        listed: false,
    }];
    let mut active = HashSet::new();
    let mut visited = HashSet::new();
    while let Some(step) = stack.pop() {
        let (id, nearest, listed) = match step {
            Step::Visit {
                id,
                nearest,
                listed,
            } => (id, nearest, listed),
            Step::Leave(id) => {
                active.remove(&id);
                continue;
            }
        };
        let tag = live(id).map(|r| &r.header.tag);
        if listed && category.is_none() && tag == Some(b"NPC_") {
            emit(id);
        }
        let mut fallback = nearest;
        let problem = if active.contains(&id) {
            format!("cycle at {id:08X}")
        } else if !visited.insert((id, nearest)) {
            continue;
        } else {
            active.insert(id);
            stack.push(Step::Leave(id));
            match tag {
                None => format!("missing or deleted form {id:08X}"),
                Some(b"LVLN") | Some(b"LVLI") if tag == Some(b"LVLN") || nearest.is_none() => {
                    match with_fields(ix, id, &|_| Ok(()), |f| Ok((f.leveled()?, f.issues.take())))
                    {
                        Ok((list, issues)) => {
                            result
                                .issues
                                .extend(issues.into_iter().map(|e| format!("{id:08X}: {e}")));
                            stack.extend(list.entries.into_iter().rev().filter_map(|entry| {
                                Some(Step::Visit {
                                    id: entry.form?,
                                    nearest,
                                    listed: true,
                                })
                            }));
                            continue;
                        }
                        Err(e) if id == root => return Err(e),
                        Err(e) => format!("list {id:08X}: {e}"),
                    }
                }
                Some(b"NPC_") => {
                    let next = with_fields(ix, id, &|_| Ok(()), |f| {
                        Ok(f.template_flags()?
                            .uses(category.unwrap_or(TemplateFlags::TRAITS))
                            .then(|| f.form(b"TPLT", &[b"LVLN", b"NPC_"])))
                    });
                    match next {
                        Ok(None) => {
                            if category.is_some() {
                                emit(id);
                            }
                            continue;
                        }
                        Ok(Some(Ok(Some(template)))) => {
                            stack.push(Step::Visit {
                                id: template,
                                nearest: Some(id),
                                listed: false,
                            });
                            continue;
                        }
                        Ok(Some(link)) => {
                            fallback = Some(id);
                            match link {
                                Ok(None) => format!("actor {id:08X} inherits without a template"),
                                Err(e) => format!("actor {id:08X} template: {e}"),
                                Ok(Some(_)) => unreachable!(),
                            }
                        }
                        Err(e) if id == root => return Err(e),
                        Err(e) => format!("actor {id:08X}: {e}"),
                    }
                }
                Some(tag) if nearest.is_some() => {
                    format!("template {id:08X} has type {}", latin1(tag))
                }
                Some(_) => {
                    emit(id);
                    continue;
                }
            }
        };
        if let Some(actor) = fallback {
            if category.is_some() {
                emit(actor);
            }
            result.issues.push(format!("actor {actor:08X}: {problem}"));
        } else {
            result.issues.push(problem);
        }
    }
    Ok(result)
}
