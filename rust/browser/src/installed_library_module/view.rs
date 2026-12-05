use super::*;

impl Panel {
    pub(super) fn render(self: &Rc<Self>) -> Result<(), JsValue> {
        let detail = self.detail.borrow();
        let detail = detail.as_ref().ok_or("Missing installed module")?;
        let module = &detail.module;
        let library = &detail.library;
        let (title, description) = LABELS.get(&module.name).map_or_else(
            || (module_title(&module.name), String::new()),
            |labels| {
                let label = if self.english { &labels.en } else { &labels.zh };
                (label.title.clone(), label.description.clone())
            },
        );
        let description = if description.is_empty() {
            description
        } else {
            format!(
                r#"<p class="research-installed-module-description">{}</p>"#,
                escape(&description)
            )
        };
        let environment = format!("{} · {}", library.environment, library.toolchain);
        let mut dependencies = String::new();
        if !module.imports.is_empty() {
            write!(
                dependencies,
                r#"<details><summary>{} ({})</summary><ul class="research-list">"#,
                self.t("模块依赖", "Module dependencies"),
                module.imports.len()
            )
            .unwrap();
            for dependency in &module.imports {
                write!(
                    dependencies,
                    r#"<li><a class="research-list-item" href="{}">{}</a></li>"#,
                    escape(&self.module_href(dependency, None, "", "")?),
                    escape(dependency)
                )
                .unwrap();
            }
            dependencies.push_str("</ul></details>");
        }
        let origin = if module.origin.kind == "upstream" {
            module.origin.repository.clone().unwrap_or_default()
        } else {
            format!(
                "{} {}",
                self.t("研究运行", "Research run"),
                module.origin.run_id.as_deref().unwrap_or("")
            )
        };
        let provenance = format!(
            "{}{}",
            facts([
                (self.t("库", "Library"), &library.id),
                (self.t("版本", "Revision"), &library.revision),
                (
                    self.t("目录摘要", "Catalog digest"),
                    &library.catalog_digest
                ),
                (self.t("证明环境", "Proof environment"), &environment),
                (
                    self.t("环境摘要", "Environment digest"),
                    &library.environment_digest
                ),
            ]),
            facts([
                (self.t("模块文件", "Module file"), &module.file),
                (self.t("源码摘要", "Source digest"), &module.sha256),
                (self.t("源码来源", "Source origin"), &origin),
                (self.t("来源提交", "Source commit"), &module.origin.commit),
            ])
        );
        let body = self.element("[data-module-body]")?;
        body.set_inner_html(&format!(
            r#"<header class="research-installed-detail-heading"><div><h2>{}</h2><code>{}</code></div>{description}
<p>{} · {} · {} {}</p>
<details class="research-installed-module-import"><summary>{}</summary>
<div class="research-installed-detail-import"><pre class="research-block-code">{}</pre>{}</div></details></header>
<section class="research-installed-interfaces" aria-labelledby="installed-interface-heading">
<div class="research-installed-interface-heading"><h2 id="installed-interface-heading">{}</h2><span role="status" data-interface-count></span></div>
<div class="research-installed-interface-toolbar" data-installed-interface-toolbar>
<label class="research-field"><span id="installed-interface-search-label">{}</span><input type="search" aria-labelledby="installed-interface-search-label" placeholder="{}"></label>
<label>{}<select><option value="">{}</option><option value="lemma">{}</option><option value="definition">{}</option></select></label>
</div>
<div class="research-installed-declarations"></div><p class="research-empty" data-interface-empty hidden>{}</p></section>
<section class="research-panel"><div class="research-section-head"><div><h2>{}</h2></div></div>
<details data-installed-source-toggle><summary>{}</summary><div data-installed-library-source></div></details>
{dependencies}<details><summary>{}</summary>{provenance}</details><p class="research-field-note">{}</p></section>
<nav class="research-installed-detail-footer" aria-label="{}"><a href="{}">← {}</a>
<button type="button" class="text-button" data-module-action="focus">{} <span aria-hidden="true">↑</span></button></nav>"#,
            escape(&title), escape(&module.name), escape(self.area(&module.area)), escape(&library.environment),
            module.entries.len(), self.t("个接口", "interfaces"), self.t("导入模块", "Import module"),
            escape(&module.import), self.copy_button(&module.name, "import"), self.t("模块接口", "Module interfaces"),
            self.t("搜索模块接口", "Search module interfaces"), self.t("数学含义、条件或 Lean 名称", "Meaning, conditions or Lean name"),
            self.t("接口类型", "Interface type"), self.t("全部接口", "All"), self.t("引理", "Lemma"), self.t("定义", "Definition"),
            if module.entries.is_empty() { self.t("此模块未列出可检索接口，可查看完整源码。", "This module lists no searchable interfaces. View its full source below.") } else {
                self.t("没有匹配的接口，请调整名称或类型筛选。", "No matching interfaces. Change the name or type filter.")
            },
            self.t("源码与来源", "Source and provenance"), self.t("查看完整源码", "View full source"),
            self.t("来源与固定版本", "Source and pinned version"),
            self.t("模块已随当前环境提供，无需重新发布；具体题目的证明状态以独立验收结果为准。", "This module is included in the current environment and needs no new publication. Each problem’s proof status comes from independent acceptance."),
            self.t("模块浏览", "Module navigation"), escape(&self.directory_href()?), self.t("返回库目录", "Back to library"),
            self.t("返回接口搜索", "Back to interface search"),
        ));
        let current = UrlSearchParams::new_with_str(&self.window.location().search()?)?;
        self.input()?
            .set_value(&current.get("interfaceQuery").unwrap_or_default());
        let kind = current
            .get("interfaceKind")
            .filter(|kind| matches!(kind.as_str(), "lemma" | "definition"))
            .unwrap_or_default();
        self.select()?.set_value(&kind);
        let document = body.owner_document().ok_or("Missing document")?;
        let mut interfaces = Vec::with_capacity(module.entries.len());
        for entry in &module.entries {
            let definition = detail.definitions.get(&entry.name);
            let context = detail.contexts.get(&entry.name);
            let definition_notes = definition
                .map(|value| value.context.documentation.as_str())
                .unwrap_or_default();
            let scope_notes = context
                .map(|value| value.documentation.as_str())
                .unwrap_or_default();
            let documentation = if definition_notes.is_empty() {
                scope_notes
            } else {
                definition_notes
            };
            let scope = context
                .or_else(|| definition.map(|value| &value.context))
                .map(|value| value.context.as_slice())
                .unwrap_or_default();
            let view = mathematics::interface(
                &entry.name,
                &entry.kind,
                &entry.ty,
                definition.map(|d| d.body.as_str()),
                documentation,
                scope,
            );
            let search = view.search_text(
                &entry.name,
                &entry.ty,
                &entry.description,
                definition_notes,
                scope_notes,
            );
            let element = document.create_element("article")?;
            element.set_class_name("research-installed-declaration");
            element.set_id(&format!("declaration-{}", entry.name));
            element.set_attribute("data-installed-library-declaration", &entry.name)?;
            element.set_attribute("data-declaration-kind", &entry.kind)?;
            self.declaration(
                &element,
                entry,
                &module.import,
                definition,
                context,
                documentation,
                &view,
            )?;
            interfaces.push(Interface {
                name: entry.name.clone(),
                kind: entry.kind.clone(),
                search,
                element,
            });
        }
        self.interfaces.replace(interfaces);
        self.filter()?;
        self.measure()?;
        self.scroll_to_hash();
        Ok(())
    }

    fn area<'a>(&self, area: &'a str) -> &'a str {
        match area {
            "Algebra" => self.t("代数", "Algebra"),
            "Analysis" => self.t("分析", "Analysis"),
            "BooleanCube" => self.t("布尔立方体", "Boolean cube"),
            "Combinatorics" => self.t("组合数学", "Combinatorics"),
            "Geometry" => self.t("几何", "Geometry"),
            "InformationTheory" => self.t("信息论", "Information theory"),
            "LinearAlgebra" => self.t("线性代数", "Linear algebra"),
            "NumberTheory" => self.t("数论", "Number theory"),
            "Probability" => self.t("概率", "Probability"),
            "RepresentationTheory" => self.t("表示论", "Representation theory"),
            _ => area,
        }
    }

    fn conditions(&self, conditions: &[mathematics::Condition<'_>]) -> String {
        if conditions.is_empty() {
            return String::new();
        }
        let mut html = String::from(r#"<ul class="research-installed-math-conditions">"#);
        for condition in conditions {
            write!(
                html,
                r#"<li><span class="research-installed-math-condition-description">{} · {}</span>
<span class="research-installed-math-expression">{}</span></li>"#,
                escape(self.t(&condition.label.0, &condition.label.1)),
                escape(self.t(condition.meaning.0, condition.meaning.1)),
                escape(condition.expression),
            )
            .unwrap();
        }
        html.push_str("</ul>");
        html
    }

    #[allow(clippy::too_many_arguments)]
    fn declaration(
        &self,
        element: &Element,
        entry: &Entry,
        import: &str,
        definition: Option<&Definition>,
        context: Option<&Context>,
        documentation: &str,
        view: &mathematics::Interface<'_>,
    ) -> Result<(), JsValue> {
        let name = entry
            .name
            .split_inclusive(['.', '_'])
            .map(escape)
            .collect::<Vec<_>>()
            .join("<wbr>");
        let (kind, conclusion) = if entry.kind == "lemma" {
            (self.t("引理", "Lemma"), self.t("数学结论", "Conclusion"))
        } else {
            (
                self.t("定义", "Definition"),
                self.t("定义正文", "Definition"),
            )
        };
        let scope = if view.scope.is_empty() {
            String::new()
        } else {
            format!(
                r#"<div><dt>{}</dt><dd data-installed-library-scope>{}</dd></div>"#,
                self.t("模块作用域中的参数", "Parameters in the module scope"),
                self.conditions(&view.scope)
            )
        };
        let (zh, en) = view.summary();
        let summary = self.t(zh, en);
        let notes = if !documentation.is_empty() && documentation != summary {
            format!(
                r#"<div class="research-installed-definition-documentation" data-installed-library-author-documentation><p class="research-field-note">{}</p><div data-prose-notes></div></div>"#,
                self.t("作者说明", "Author notes"),
            )
        } else {
            String::new()
        };
        let signature = if let Some(definition) = definition {
            let label = self.t(
                "原始定义与模块上下文",
                "Original definition and module context",
            );
            let line = definition.context.line;
            let location = if self.english {
                format!("Line {line}")
            } else {
                format!("第 {line} 行")
            };
            let signature = definition
                .context
                .context
                .iter()
                .map(String::as_str)
                .chain(std::iter::once(definition.source.as_str()))
                .collect::<Vec<_>>()
                .join("\n\n");
            format!(
                r#"<details class="research-installed-signature research-installed-definition-source"><summary>{label} · {location}</summary>
<pre class="research-block-code" data-installed-definition-source>{}</pre></details>"#,
                escape(&signature)
            )
        } else {
            let signature = context
                .into_iter()
                .flat_map(|context| &context.context)
                .map(String::as_str)
                .chain(std::iter::once(entry.ty.as_str()))
                .collect::<Vec<_>>()
                .join("\n\n");
            format!(
                r#"<details class="research-installed-signature"><summary>{}</summary>
<pre class="research-block-code" data-installed-library-signature>{}</pre></details>"#,
                self.t(
                    "原始 Lean 类型与模块上下文",
                    "Original Lean type and module context"
                ),
                escape(&signature)
            )
        };
        let usage = format!("{import}\n\n#check {}\n#check @{}", entry.name, entry.name);
        element.set_inner_html(&format!(
            r#"<div><h3><a data-interface-link>{name}</a></h3><span>{kind}</span></div>
<div class="research-installed-math" data-installed-library-mathematics>
<div class="research-installed-math-summary"></div>
<dl class="research-installed-math-facts"><div><dt>{conclusion}</dt><dd><span class="research-installed-math-expression" data-installed-library-conclusion>{}</span></dd></div>
<div><dt>{}</dt><dd>{}<p class="research-field-note">{}</p></dd></div>{scope}</dl>{notes}</div>
<details class="research-installed-usage"><summary>{}</summary><pre class="research-block-code" data-installed-library-usage>{}</pre></details>{signature}
<div class="research-installed-declaration-actions"><a class="text-button" data-installed-library-reference="{}" href="{}" aria-label="{}{}">{} →</a>{}{}</div>"#,
            escape(view.expression), self.t("条件与参数", "Conditions and inputs"), self.conditions(&view.conditions),
            self.t("同时展示源码中所在模块作用域的参数与假设；作用域可能含未使用的变量，#check @ 可查看 Lean 实际隐式参数。",
                "The module context shows variables and assumptions in the source scope, which may include unused variables; #check @ displays Lean’s actual implicit parameters."),
            self.t("最小 Lean 用法", "Minimal Lean usage"), escape(&usage), escape(&entry.name),
            escape(&self.reference_href(&entry.name)?), self.t("在工作台引用：", "Reference in workbench: "),
            escape(&entry.name), self.t("在工作台引用", "Reference in workbench"),
            self.copy_button(&entry.name, "name"), self.copy_button(&entry.name, "link"),
        ));
        if let Some(host) = element.query_selector(".research-installed-math-summary")? {
            self.prose.render_route(&host, summary, true)?;
        }
        if let Some(host) = element.query_selector("[data-prose-notes]")? {
            self.prose.render_route(&host, documentation, true)?;
        }
        Ok(())
    }
}

fn facts<const N: usize>(values: [(&str, &String); N]) -> String {
    let mut html = String::from(r#"<dl class="research-facts">"#);
    for (label, value) in values {
        write!(
            html,
            "<div><dt>{label}</dt><dd>{}</dd></div>",
            escape(value)
        )
        .unwrap();
    }
    html.push_str("</dl>");
    html
}

fn module_title(name: &str) -> String {
    let name = name.rsplit('.').next().unwrap_or(name);
    let value = js_sys::JsString::from(name);
    let camel = js_sys::RegExp::new("([a-z0-9])([A-Z])", "gu");
    let acronym = js_sys::RegExp::new("([A-Z])([A-Z][a-z])", "gu");
    String::from(
        value
            .replace_by_pattern(&camel, "$1 $2")
            .replace_by_pattern(&acronym, "$1 $2"),
    )
}
