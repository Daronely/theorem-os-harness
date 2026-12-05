use crate::{browser_prose::Prose, markup_text::text, research_page::field};
use js_sys::{Array, Function, JsString};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::Element;

fn string(item: &JsValue, name: &str) -> String {
    field(item, name).as_string().unwrap_or_default()
}

fn array(item: &JsValue, name: &str) -> Array {
    field(item, name).dyn_into().unwrap_or_default()
}

fn lower(value: &str) -> String {
    JsString::from(value).to_locale_lower_case(None).into()
}

struct DiscoveryMatch {
    terms: Vec<String>,
    declarations: Vec<String>,
    same_environment: bool,
}

impl DiscoveryMatch {
    fn score(&self) -> usize {
        2 * self.terms.len() + self.declarations.len().min(3)
    }
}

/// Rank literal matches independently of whether the proof environment matches.
fn discovery_match(
    asset: &JsValue,
    mathematics: &JsValue,
    target: &str,
    terms: &[String],
) -> DiscoveryMatch {
    let declarations: Vec<_> = array(mathematics, "declarations")
        .iter()
        .map(|item| {
            let name = string(&item, "name");
            let evidence = lower(&format!("{} {}", name, string(&item, "type")));
            (name, evidence)
        })
        .collect();
    let usage = field(mathematics, "usage");
    let evidence = lower(
        &[
            string(asset, "name"),
            string(asset, "description"),
            string(asset, "area"),
            string(&usage, "conditions"),
            string(&usage, "result"),
        ]
        .join(" "),
    );
    let searchable = [evidence.as_str()]
        .into_iter()
        .chain(declarations.iter().map(|(_, evidence)| evidence.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    let matched: Vec<_> = terms
        .iter()
        .map(|term| (term, lower(term)))
        .filter(|(_, term)| searchable.contains(term))
        .collect();
    DiscoveryMatch {
        declarations: declarations
            .iter()
            .filter(|(_, evidence)| matched.iter().any(|(_, term)| evidence.contains(term)))
            .map(|(name, _)| name.clone())
            .collect(),
        terms: matched.into_iter().map(|(term, _)| term.clone()).collect(),
        same_environment: string(mathematics, "environment") == target,
    }
}

fn add(parent: &Element, tag: &str, class: &str, label: &str) -> Result<Element, JsValue> {
    let element = parent
        .owner_document()
        .ok_or("Missing directory document")?
        .create_element(tag)?;
    if !class.is_empty() {
        element.set_class_name(class);
    }
    if !label.is_empty() {
        element.set_text_content(Some(label));
    }
    parent.append_child(&element)?;
    Ok(element)
}

fn label<'a>(english: bool, value: &'a str, zh: &'a str, en: &'a str) -> &'a str {
    if value.is_empty() {
        if english { en } else { zh }
    } else {
        value
    }
}

struct Card {
    asset: JsValue,
    release: JsValue,
    mathematics: JsValue,
    matching: Option<DiscoveryMatch>,
}

impl Card {
    fn details(&self, personal: bool, english: bool) -> Vec<String> {
        if !personal && self.mathematics.is_object() {
            return vec![
                string(&self.mathematics, "environment"),
                format!(
                    "{} {}",
                    array(&self.mathematics, "declarations").length(),
                    text(english, "条数学声明", "declarations")
                ),
            ];
        }
        let draft = field(&self.asset, "draft");
        let published = field(&self.release, "content");
        let content = if personal && draft.is_object() || !published.is_object() {
            draft
        } else {
            published
        };
        let plan = field(&content, "modulePlan");
        if plan.is_object() {
            let environment = string(&content, "environment");
            return vec![
                label(
                    english,
                    &environment,
                    "工作台默认环境",
                    "Workbench environment",
                )
                .to_owned(),
                format!(
                    "{} {}",
                    array(&plan, "custom").length(),
                    text(english, "条研究规则", "research rules")
                ),
            ];
        }
        if field(&content, "instructions").is_string() {
            let mut chips: Vec<_> = array(&content, "slots")
                .iter()
                .filter_map(|slot| slot.as_string())
                .collect();
            chips.push(format!(
                "{} {}",
                array(&content, "steps").length(),
                text(english, "个步骤", "steps")
            ));
            return chips;
        }
        let source = field(&content, "source");
        if source.is_object() {
            return vec![
                if string(&source, "kind") == "run" {
                    text(english, "研究运行来源", "Research-run source")
                } else {
                    text(english, "知识目录来源", "Knowledge-catalog source")
                }
                .to_owned(),
            ];
        }
        Vec::new()
    }

    fn render(
        &self,
        parent: &Element,
        prose: &std::rc::Rc<Prose>,
        mine: bool,
        recommended: bool,
        english: bool,
        href: &Function,
    ) -> Result<(), JsValue> {
        let id = field(&self.asset, "id");
        let version = string(&self.release, "version");
        let href = href
            .call2(&JsValue::UNDEFINED, &id, &field(&self.release, "version"))?
            .as_string()
            .ok_or("Missing directory card link")?;
        let personal = mine && field(&self.asset, "editable").as_bool() == Some(true);
        let has_release = self.release.is_object();
        let shown = if personal || !has_release {
            &self.asset
        } else {
            &self.release
        };
        let article = add(parent, "article", "research-directory-card", "")?;
        if personal {
            add(
                &article,
                "span",
                "research-eyebrow",
                text(english, "个人草稿", "Personal draft"),
            )?;
        }
        let heading = add(
            &article,
            "a",
            "research-card-heading",
            &string(shown, "name"),
        )?;
        heading.set_attribute("href", &href)?;
        let description = add(&article, "div", "research-card-description", "")?;
        let prose_text = string(shown, "description");
        prose.render_route(
            &description,
            label(
                english,
                &prose_text,
                "作者尚未补充用途说明。",
                "The author has not added a description.",
            ),
            true,
        )?;
        let meta = add(&article, "div", "research-item-meta", "")?;
        add(
            &meta,
            "span",
            "",
            label(
                english,
                &string(shown, "area"),
                "未标注领域",
                "No field specified",
            ),
        )?;
        if !personal {
            let recommended = recommended && string(&self.asset, "type") == "mathematics";
            let release = if has_release {
                format!(
                    "{}{}",
                    if recommended {
                        text(english, "推荐 ", "Recommended ")
                    } else {
                        ""
                    },
                    version
                )
            } else {
                text(english, "尚无可选版本", "No selectable release").to_owned()
            };
            let release = add(&meta, "span", "", &release)?;
            if has_release && recommended {
                release.set_attribute("data-library-recommended-release", &version)?;
            }
        }
        let visibility = string(shown, "visibility");
        let visibility_label = match visibility.as_str() {
            "private" => text(english, "仅自己", "Private"),
            "public" => text(english, "公开", "Public"),
            _ => visibility.as_str(),
        };
        add(&meta, "span", "research-state", visibility_label)?
            .set_attribute("data-state", &visibility)?;
        let details = self.details(personal, english);
        if !details.is_empty() {
            let chips = add(&article, "div", "research-chips", "")?;
            for detail in &details {
                add(&chips, "span", "research-chip", detail)?;
            }
        }
        if let Some(matching) = &self.matching {
            let matched = add(&article, "div", "research-library-match", "")?;
            matched.set_attribute("data-library-match", &id.as_string().unwrap_or_default())?;
            let environment = if matching.same_environment {
                text(english, "证明环境相同", "Same proof environment")
            } else {
                text(english, "证明环境不同", "Different proof environment")
            };
            add(&matched, "span", "", environment)?;
            let terms = if matching.terms.is_empty() {
                text(english, "未找到目标词重合", "No shared goal terms").to_owned()
            } else {
                format!(
                    "{}{}",
                    text(english, "文字匹配：", "Matching terms: "),
                    matching.terms.join(" · ")
                )
            };
            add(&matched, "span", "", &terms)?;
            if !matching.declarations.is_empty() {
                add(
                    &matched,
                    "span",
                    "",
                    &format!(
                        "{}{}",
                        text(english, "相关声明：", "Matching declarations: "),
                        matching.declarations[..matching.declarations.len().min(3)].join(" · ")
                    ),
                )?;
            }
        }
        let status = add(&article, "p", "research-status", "")?;
        if has_release && personal {
            let document = status
                .owner_document()
                .ok_or("Missing directory document")?;
            status.append_child(&document.create_text_node(text(
                english,
                "已发布版本：",
                "Published version: ",
            )))?;
            add(
                &status,
                "a",
                "",
                &format!("{} · {}", string(&self.release, "name"), version),
            )?
            .set_attribute("href", &href)?;
        } else {
            status.set_text_content(Some(if has_release {
                text(
                    english,
                    "已发布固定版本，可查看内容与依赖。",
                    "A fixed version is published. View its contents and dependencies.",
                )
            } else if array(&self.asset, "releases").length() > 0 {
                text(
                    english,
                    "已有版本均已撤回，当前无可选版本。",
                    "Previous versions are withdrawn. No version is currently selectable.",
                )
            } else {
                text(
                    english,
                    "尚未发布，草稿不能用于新研究。",
                    "Unpublished. Drafts cannot be used in new research.",
                )
            }));
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub fn render_research_library_directory(
    host: &Element,
    assets: &Array,
    filters: &JsValue,
    terms: &Array,
    href: &Function,
    english: bool,
) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Missing browser window")?;
    let document = host.owner_document().ok_or("Missing directory document")?;
    let prose = Prose::workbench(window, document)?;
    let mine = field(filters, "mine").as_bool() == Some(true);
    let mathematics = field(filters, "mathematics").as_bool() == Some(true);
    let environment = string(filters, "environment");
    let target = field(filters, "target").as_string().filter(|_| mathematics);
    let filter_keywords = field(filters, "filterKeywords").as_bool() == Some(true);
    let terms: Vec<_> = terms.iter().filter_map(|term| term.as_string()).collect();
    let mut cards: Vec<_> = assets
        .iter()
        .filter_map(|asset| {
            let release = field(&asset, "release");
            let verified = field(&release, "mathematics");
            if mathematics
                && !environment.is_empty()
                && string(&verified, "environment") != environment
            {
                return None;
            }
            let matching = target
                .as_ref()
                .map(|target| discovery_match(&asset, &verified, target, &terms));
            if filter_keywords
                && matching
                    .as_ref()
                    .is_some_and(|matching| matching.terms.is_empty())
            {
                return None;
            }
            Some(Card {
                asset,
                release,
                mathematics: verified,
                matching,
            })
        })
        .collect();
    if target.is_some() {
        cards.sort_by(|a, b| {
            let score = |card: &Card| card.matching.as_ref().map_or(0, DiscoveryMatch::score);
            // The directory timestamps are UTC ISO 8601 strings.
            score(b)
                .cmp(&score(a))
                .then_with(|| string(&b.asset, "updatedAt").cmp(&string(&a.asset, "updatedAt")))
        });
    }
    host.set_text_content(None);
    let mut count = format!("{} {}", cards.len(), text(english, "项资源", "resources"));
    if mine {
        count.push_str(" · ");
        count.push_str(text(
            english,
            "包含自己的草稿与发布版本",
            "Includes your drafts and releases",
        ));
    }
    add(host, "p", "research-status", &count)?.set_attribute("role", "status")?;
    let grid = add(host, "div", "research-directory-grid", "")?;
    for card in &cards {
        card.render(&grid, &prose, mine, !environment.is_empty(), english, href)?;
    }
    if cards.is_empty() {
        let label = if mine {
            text(
                english,
                "还没有匹配的个人资源。可以创建草稿，或调整筛选。",
                "No matching resources of your own. Create a draft or change the filters.",
            )
        } else {
            text(
                english,
                "暂无匹配的共享成果，请调整关键词或领域。",
                "No matching shared resources. Try another keyword or field.",
            )
        };
        add(host, "p", "research-empty", label)?;
    }
    Ok(())
}
