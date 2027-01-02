//! The norm, read from the files that DSN-Val itself uses.
use crate::{
    Output,
    dsl::{Language, PAIRS, Parsed},
    emf::{self, Element},
    java,
    model::{
        Active, Block, Edition, Format, Id, Native, Nature, Norm, Path, Profile, Ref, Rule,
        RuleText, Severity, Spec, Test, Usage,
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Read,
};

/// What a build reads stays in memory until it ends.
type Text = &'static str;
type Object = Element<'static>;
type Tables = HashMap<Text, BTreeSet<String>>;
/// The numbers of the fields and blocks, by the identifiers of their objects.
type Ids = HashMap<Text, Id>;

/// The files of an official archive.
pub struct Source {
    edition: Edition,
    files: HashMap<String, Vec<u8>>,
    standard: &'static emf::File,
    types: &'static emf::File,
    sources: &'static emf::File,
    rules: &'static emf::File,
    blocks: Vec<Found>,
}

/// A block of the norm.
struct Found {
    id: Text,
    object: Object,
    /// Nothing at the top of the file.
    parent: Option<Text>,
    /// Its place among the blocks of its parent.
    order: usize,
    /// With their complete names.
    fields: Vec<(Text, Object)>,
}

/// Unpack the wanted files of an archive, and check their sizes and checksums.
fn unpack(data: &[u8], wanted: impl Fn(&str) -> bool) -> Result<HashMap<String, Vec<u8>>> {
    let archive = rawzip::ZipArchive::from_slice(data).context("unreadable archive")?;
    let mut entries = archive.entries();
    let mut files = HashMap::new();
    while let Some(entry) = entries.next_entry()? {
        let path = String::from(entry.file_path().try_normalize()?.as_ref());
        if wanted(&path) {
            let content = archive.get_entry(entry.wayfinder())?;
            let inflate = flate2::bufread::DeflateDecoder::new(content.data());
            let mut file = Vec::new();
            let mut reader = content.verifying_reader(inflate);
            reader.read_to_end(&mut file).with_context(|| path.clone())?;
            let name = path.rsplit('/').next().unwrap_or_default();
            files.insert(name.to_string(), file);
        }
    }
    Ok(files)
}

/// The blocks below a message or a block, at any depth.
fn blocks(parent: Object, above: Option<Text>) -> Result<Vec<Found>> {
    let children = ["headerBlock", "children", "declarationBlock", "footerBlock"];
    let mut found = Vec::new();
    for (order, object) in children.into_iter().flat_map(|name| parent.list(name)).enumerate() {
        let id = object.text("id")?;
        let fields = object.list("fields");
        let fields =
            fields.map(|field| Ok((&*format!("{id}.{}", field.text("id")?).leak(), field)));
        let fields = fields.collect::<Result<_>>()?;
        found.push(Found { id, object, parent: above, order, fields });
        found.extend(blocks(object, Some(id))?);
    }
    Ok(found)
}

/// The items of a macro such as {'01', '02'}.
fn set(expression: &str) -> Option<Vec<&str>> {
    let body = expression.trim().strip_prefix('{')?.strip_suffix('}')?;
    Some(body.split(',').map(|item| item.trim().trim_matches('\'')).collect())
}

fn usage(object: Object) -> Option<Usage> {
    Some(match object.get("usage")? {
        "Mandatory" => Usage::Mandatory,
        "Conditional" => Usage::Conditional,
        "Forbidden" => Usage::Forbidden,
        _ => Usage::Optional,
    })
}

/// The formats by the identifier of their data type.
fn formats(
    output: &mut Output,
    types: Object,
    sources: Object,
) -> Result<HashMap<Text, Ref<Format>>> {
    // The data types only hold the identifiers of these.
    let files =
        sources.list("datasources").map(|source| Ok((source.id(), source.text("filename")?)));
    let files = files.collect::<Result<HashMap<_, _>>>()?;
    let format = |kind: Object| {
        let source = kind.get("regexp").filter(|source| !source.is_empty());
        let values = || kind.list("values");
        let tables = kind.list("externalDataTables").map(|table| {
            files.get(table.one("dataSource")?.id()).copied().context("unknown data source")
        });
        let format = Format {
            nature: match kind.get("nature") {
                Some("Numeric") => Nature::Numeric,
                Some("Date") => Nature::Date,
                Some("Enumeration") => Nature::Enumeration,
                Some("ExternalReferential") => Nature::ExternalReferential,
                _ => Nature::Text,
            },
            pattern: source.map(|source| output.pattern(source)).transpose()?,
            min: kind.number("minLength").try_into()?,
            max: kind.number("maxLength").try_into()?,
            values: values().map(|value| value.text("id")).collect::<Result<_>>()?,
            meanings: values().map(|v| v.get("name").unwrap_or_default().trim()).collect(),
            tables: tables.collect::<Result<_>>()?,
        };
        Ok((kind.id(), output.formats.add(format)))
    };
    types.list("datatypes").map(format).collect()
}

/// The spelling of the BAN report, used for diagnostics and inhibitions.
fn report_code(code: Text) -> Text {
    match code {
        "S21.G00.30.025/CCH -11" => "S21.G00.30.025/CCH-11",
        "S21.G00.30.029/CCH -11" => "S21.G00.30.029/CCH-11",
        "S21.G00.30.020/CCH14" => "S21.G00.30.020/CCH-14",
        "S21.G00.30_012_CSL_11" => "S21.G00.30.012/CSL-11",
        _ => code,
    }
}

/// The French text of a rule. DSN-Val stores a placeholder for some of them.
fn message(code: &str, text: &str) -> Text {
    let lines: Vec<_> = text.lines().map(str::trim).collect();
    let text = lines.join("\n");
    match (java::message(code), text.trim()) {
        (Some(message), _) => message,
        (None, text) if text.to_lowercase() == "valeurs autorisées" => {
            "La valeur n'est pas autorisée pour cette rubrique."
        }
        (None, text) => String::from(text).leak(),
    }
}

/// What a rule does, and the fields that it names.
fn test(
    output: &mut Output,
    language: &Language<'_>,
    owner: Id,
    subject: Id,
    rule: Object,
) -> Result<(Test, Vec<Text>)> {
    let (code, written) = (report_code(rule.text("name")?), rule.get("dslExpression"));
    let special = java::expression(code);
    // DSN-Val requires the field at exactly 184 days, even though the
    // extracted expression uses a strict comparison.
    let text = match (&special, written) {
        _ if let Some(test) = java::test(code) => return Ok((test, Vec::new())),
        (Some(special), _) => special.clone(),
        (None, Some("isInPeriodAttachement(S21.G00.78.005)")) => {
            return Ok((Test::Native(Native::AttachmentPeriod), Vec::new()));
        }
        (None, text) if code == "S21.G00.40.082/CCH-12" => {
            text.context("no expression")?.replace("184) <", "184) <=")
        }
        (None, text) => text.context("unknown Java rule")?.into(),
    };
    let subject = output.name(subject).text;
    let Parsed { code, mut operands, fields } = language.parse(output, owner, subject, &text)?;
    if special.is_some() {
        // Run character checks even on values that failed a format check.
        operands.clear();
    }
    let fields = fields.into_iter().map(|field| Ok(output.name(output.id(field)?).text));
    let fields = fields.collect::<Result<_>>()?;
    Ok((Test::Compiled { function: output.functions.add(code).0.into(), operands }, fields))
}

impl Source {
    /// Read an official archive, where the norm is a jar.
    pub fn read(edition: Edition, archive: &[u8]) -> Result<Self> {
        let jars = unpack(archive, |path| {
            path.starts_with("plugins/n4ds.dsn.p03v01.all_") && path.ends_with(".jar")
        })?;
        let jar = jars.values().next().context("this archive is not a DSN-Val release")?;
        // No rule reads the largest table.
        let files = unpack(jar, |path| {
            path.ends_with(".saturne") || path.ends_with(".csv") && !path.contains("-EFE-")
        })?;
        let open = |suffix: &str| {
            let name = format!("N4DS_bundle{suffix}.saturne");
            let file = files.get(&name).with_context(|| format!("no {name}"))?;
            Ok::<&'static _, anyhow::Error>(Box::leak(Box::new(emf::read(file).context(name)?)))
        };
        let (standard, types) = (open("")?, open("DataTypes")?);
        let (sources, rules) = (open("DataSources")?, open("Rules")?);
        let root = standard.root()?;
        let release = root.text("description")?;
        ensure!(edition.release() == release, "the archive holds DSN-Val {release}");
        let blocks = blocks(root.one("message")?, None)?;
        Ok(Self { edition, files, standard, types, sources, rules, blocks })
    }

    /// The names of its blocks and fields.
    pub fn names(&self) -> impl Iterator<Item = Text> {
        self.blocks
            .iter()
            .flat_map(|block| block.fields.iter().map(|(name, _)| *name).chain([block.id]))
    }

    /// The blocks without their rules.
    fn structure(&self, output: &mut Output) -> Result<BTreeMap<Id, Block>> {
        let formats = formats(output, self.types.root()?, self.sources.root()?)?;
        let block = |found: &Found| {
            let children = self.blocks.iter().filter(|block| block.parent == Some(found.id));
            let mut children = children.map(|b| output.id(b.id)).collect::<Result<Vec<_>>>()?;
            // In the order of the reports.
            children.sort();
            let mut fields = Vec::new();
            for (name, field) in &found.fields {
                let format = formats.get(field.one("dataType")?.id());
                fields.push(Spec {
                    id: output.id(name)?,
                    name: field.text("name")?.trim(),
                    usage: usage(*field).unwrap_or(Usage::Optional),
                    format: *format.context("unknown data type")?,
                });
            }
            fields.sort_by_key(|spec| spec.id);
            let block = Block {
                id: output.id(found.id)?,
                name: found.object.text("name")?.trim(),
                parent: found.parent.map(|parent| output.id(parent)).transpose()?,
                children,
                order: found.order,
                min: found.object.number("lowerBound").try_into()?,
                max: found.object.number("upperBound").try_into().ok(),
                forbidden: false,
                fields,
                rules: Vec::new(),
            };
            Ok((block.id, block))
        };
        self.blocks.iter().map(block).collect()
    }

    /// Every object of the files in the features of this name.
    fn all(&self, feature: &str) -> impl Iterator<Item = Object> {
        let files = [self.standard, self.types, self.sources, self.rules];
        files.into_iter().flat_map(emf::File::elements).flat_map(move |object| object.list(feature))
    }

    /// The values of a macro such as `'csv://NAME#1'`, which names a file and a column, and
    /// each with the third column.
    fn table(&self, expression: &str) -> Option<[BTreeSet<String>; 2]> {
        let address = expression.strip_prefix("'csv://")?.strip_suffix('\'')?;
        let (file, column) = address.split_once('#')?;
        let file = format!("{}.csv", file.trim_end_matches(".csv"));
        let column = column.parse::<usize>().ok()?.checked_sub(1)?;
        let text = str::from_utf8(self.files.get(&file)?).ok()?;
        let mut sources = self.sources.root().ok()?.list("datasources");
        let source = sources.find(|source| source.get("filename") == Some(&file))?;
        let titles = source.number("titleLineNumber").try_into().unwrap_or(0);
        let lines = text.trim_start_matches('\u{feff}').lines().skip(titles);
        let (mut values, mut pairs) = (BTreeSet::new(), BTreeSet::new());
        for line in lines {
            let cell = |at| line.split(';').nth(at).filter(|cell| !cell.is_empty());
            let Some(value) = cell(column) else { continue };
            values.insert(value.into());
            pairs.extend(cell(2).map(|third| format!("{value}{third}")));
        }
        Some([values, pairs])
    }

    /// Whether DSN-Val runs a rule for at least one kind of declaration.
    fn runs(&self, rule: &Object) -> bool {
        // Only a function that nothing calls would schedule this one in 2026.
        let orphan = rule.get("name") == Some("S21.G00.11.024/CCH-11");
        rule.get("criticity") != Some("Inactive") && !(orphan && self.edition == Edition::P26V01)
    }

    /// Add the rules to the blocks that run them.
    fn rules(
        &self,
        output: &mut Output,
        ids: &Ids,
        base: &mut BTreeMap<Id, Block>,
    ) -> Result<Tables> {
        let (mut aliases, mut sets, mut tables) = (HashMap::new(), HashMap::new(), Tables::new());
        for alias in self.all("aliases") {
            let target = ids.get(alias.one("reference")?.id()).context("unknown alias target")?;
            aliases.insert(alias.text("name")?, output.name(*target).text);
        }
        for definition in self.all("macros") {
            let name = definition.text("name")?;
            let text = definition.get("expression").unwrap_or_default();
            if let Some([values, pairs]) = self.table(text) {
                tables.insert(name, values);
                if name == "REF_IVO_COL1" {
                    // Independent membership would lose the row of each value.
                    tables.insert(PAIRS, pairs);
                }
            } else if let Some(items) = set(text) {
                sets.insert(name, items);
            }
        }
        let blocks = base.clone();
        let language = Language { blocks: &blocks, aliases, sets, tables: &tables };
        for rule in self.rules.root()?.list("rules").filter(|rule| self.runs(rule)) {
            let code = report_code(rule.text("name")?);
            let subject = *ids.get(rule.one("subject")?.id()).context("unknown subject")?;
            let context = rule.list("context").next().and_then(|block| ids.get(block.id()));
            let owner = context.copied().unwrap_or(output.block_of(subject));
            let (test, fields) = test(output, &language, owner, subject, rule).context(code)?;
            let severity = match rule.get("criticity") {
                Some("NotBlocking") => Severity::Warning,
                _ => Severity::Error,
            };
            let message = message(code, rule.text("message")?);
            let rule = output.rules.add(Rule {
                text: RuleText { code, severity, message, fields },
                subject: language.path(output, owner, subject)?,
                fallback: language.fallback(owner, output.block_of(subject))?,
                test,
            });
            let block = base.get_mut(&owner).context("unknown context")?;
            block.rules.push(Active { rule, if_absent: false });
        }
        Ok(tables)
    }

    /// The norm without its tables, and the values of each of them by name.
    pub fn norm(&self, output: &mut Output) -> Result<(Norm, Tables)> {
        let root = self.standard.root()?;
        let mut base = self.structure(output)?;
        let objects = self.blocks.iter().flat_map(|block| {
            let fields = block.fields.iter().map(|(name, field)| (*name, *field));
            fields.chain([(block.id, block.object)])
        });
        let ids = objects.map(|(name, object)| Ok((object.id(), output.id(name)?)));
        let ids = ids.collect::<Result<Ids>>()?;
        let tables = self.rules(output, &ids, &mut base)?;
        let codes = self
            .rules
            .root()?
            .list("rules")
            .map(|rule| Ok((rule.id(), report_code(rule.text("name")?))));
        let values = self.types.root()?.list("datatypes").flat_map(|kind| kind.list("values"));
        let values = values.map(|value| Ok((value.id(), value.text("id")?)));
        let texts = codes.chain(values).collect::<Result<HashMap<_, _>>>()?;
        let profiles = root.list("declarations");
        let profiles =
            profiles.map(|declaration| profile(output, declaration, &base, &ids, &texts));
        let profiles = profiles.collect::<Result<_>>()?;
        let known = (0..).map(Id).zip(&output.names).map(|(id, name)| {
            base.get(&name.block).is_some_and(|block| block.fields.iter().any(|f| f.id == id))
        });
        let norm = Norm {
            edition: self.edition,
            known: known.collect(),
            allowed: output.pattern(root.text("allowedCharactersRegex")?)?,
            tables: Vec::new(),
            base: output.blocks(&base),
            profiles,
        };
        Ok((norm, tables))
    }
}

/// Apply the changes that one kind of declaration makes to the norm.
fn profile(
    output: &mut Output,
    declaration: Object,
    base: &BTreeMap<Id, Block>,
    ids: &Ids,
    texts: &HashMap<Text, Text>,
) -> Result<Profile> {
    let text = |object: Object| texts.get(object.id()).context("unknown value").copied();
    let keys = declaration.list("keyValues").map(|key| {
        let field = ids.get(key.one("key")?.id()).context("unknown key")?;
        Ok((*field, key.list("value").map(text).collect::<Result<_>>()?))
    });
    let keys = keys.collect::<Result<_>>()?;
    let mut blocks = base.clone();
    let mut inhibited = HashSet::new();
    for change in declaration.list("refinements") {
        for rule in change.list("inhibitedRules") {
            inhibited.insert(text(rule)?);
        }
        let target = change.list("field").chain(change.list("block")).next();
        let target = target.and_then(|target| ids.get(target.id())).context("unknown target")?;
        let block = blocks.get_mut(&output.block_of(*target)).context("unknown block")?;
        if let Some(field) = block.fields.iter_mut().find(|field| field.id == *target) {
            field.usage = usage(change).unwrap_or(field.usage);
            continue;
        }
        let bound = |name| change.list(name).next().map_or(0, |b| b.number("newBound"));
        block.min = bound("lowerBound").try_into()?;
        block.max = bound("upperBound").try_into().ok();
        if usage(change) == Some(Usage::Forbidden) {
            block.forbidden = true;
            block.max = Some(0);
        }
    }
    let usages: HashMap<_, _> = blocks
        .values()
        .flat_map(|block| {
            block.fields.iter().map(|spec| (spec.id.0, (block.forbidden, spec.usage)))
        })
        .collect();
    for block in blocks.values_mut() {
        block.rules.retain_mut(|active| {
            let Rule { text, subject: Path { id, .. }, test, .. } = output.rules.get(active.rule);
            let (forbidden, usage) = usages.get(&id.0).copied().unwrap_or((false, Usage::Optional));
            active.if_absent = usage == Usage::Forbidden && matches!(test, Test::Compiled { .. });
            // A forbidden block replaces every check on its fields, except
            // that its identifiers still collide.
            let covered = forbidden && !matches!(test, Test::Unique);
            !covered && !inhibited.contains(text.code)
        });
    }
    Ok(Profile { keys, blocks: output.blocks(&blocks) })
}
