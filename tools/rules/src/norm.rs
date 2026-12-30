//! The norm, read from the files that DSN-Val itself uses.
use crate::{
    dsl,
    emf::{self, Element},
    java,
};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Read,
    rc::Rc,
};

use dsl::{Expr, Path};

/// A norm that the engine supports.
#[derive(Clone, Copy, Debug)]
pub struct Edition {
    /// The variant of `Edition` in the engine.
    pub name: &'static str,
    /// The DSN-Val release that the engine reproduces.
    pub release: &'static str,
}

/// From the oldest.
pub const EDITIONS: [Edition; 2] = [
    Edition { name: "P26V01", release: "2026.1.0.20" },
    Edition { name: "P27V01", release: "2027.1.0.7" },
];

pub struct Norm {
    pub edition: Edition,
    /// The characters allowed in every value.
    pub allowed: String,
    pub tables: Tables,
    /// The norm before the changes that each kind of declaration makes.
    pub base: Blocks,
    pub profiles: Vec<Profile>,
}

pub type Tables = HashMap<String, BTreeSet<String>>;
pub type Blocks = BTreeMap<String, Block>;

/// The norm for one kind of declaration.
pub struct Profile {
    /// The values that select it, by field.
    pub keys: Vec<(String, Vec<String>)>,
    pub blocks: Blocks,
}

#[derive(Clone)]
pub struct Block {
    pub name: String,
    pub parent: String,
    pub children: Vec<String>,
    pub order: usize,
    pub min: usize,
    pub max: Option<usize>,
    pub forbidden: bool,
    pub fields: BTreeMap<String, Spec>,
    pub rules: Vec<Active>,
}

#[derive(Clone)]
pub struct Spec {
    pub name: String,
    pub usage: Usage,
    pub format: Rc<Format>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Usage {
    Mandatory,
    Conditional,
    Optional,
    Forbidden,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nature {
    Text,
    Numeric,
    Date,
    Enumeration,
    ExternalReferential,
}

/// What a value may look like.
pub struct Format {
    pub nature: Nature,
    pub pattern: Option<String>,
    pub min: usize,
    pub max: usize,
    pub values: Vec<String>,
    /// What each of the values means.
    pub meanings: Vec<String>,
    pub tables: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum Severity {
    Error,
    Warning,
}

pub struct Rule {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    pub subject: Path,
    /// Where to report the absence of the subject.
    pub fallback: Path,
    /// The fields that it names, if the norm says so.
    pub fields: BTreeSet<String>,
    pub test: Test,
}

pub enum Test {
    Dsl {
        expr: Expr,
        /// Fields whose unusable values silence the rule.
        operands: Vec<Operand>,
    },
    /// The subject never repeats inside the block that runs the rule.
    Unique,
    /// A function of the engine.
    Java(&'static str),
}

/// A field that a rule names.
pub enum Operand {
    Single(Path),
    /// Repeats, so only the occurrence next to the subject counts.
    BesideSubject(String),
}

/// A rule of one profile.
#[derive(Clone)]
pub struct Active {
    pub rule: Rc<Rule>,
    /// The subject is forbidden, which already covers its presence.
    pub if_absent: bool,
}

/// The block part of an identifier, such as S21.G00.30.
pub fn block_of(id: &str) -> &str {
    id.get(..10).unwrap_or(id)
}

/// Rewrite a Java pattern that must match a whole text.
pub fn full_pattern(source: &str) -> Result<String> {
    // Java's default digit and whitespace classes are ASCII-only.
    let source = source.replace(r"\d", "[0-9]").replace(r"\s", r"[\x09-\x0d ]").replace(r"\/", "/");
    let source = format!(r"\A(?:{source})\z");
    Regex::new(&source)?;
    Ok(source)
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

/// The items of a macro such as {'01', '02'}.
fn set(expression: &str) -> Option<Vec<String>> {
    let body = expression.trim().strip_prefix('{')?.strip_suffix('}')?;
    let items = body.split(',');
    Some(items.map(|item| item.trim().trim_matches('\'').to_string()).collect())
}

/// The values of a macro such as `'csv://NAME#1'`, which names a file and a column.
fn table(
    expression: &str,
    files: &HashMap<String, Vec<u8>>,
    titles: &HashMap<&str, usize>,
) -> Option<[BTreeSet<String>; 2]> {
    let address = expression.strip_prefix("'csv://")?.strip_suffix('\'')?;
    let (file, column) = address.split_once('#')?;
    let file = format!("{}.csv", file.trim_end_matches(".csv"));
    let column = column.parse::<usize>().ok()?.checked_sub(1)?;
    let text = str::from_utf8(files.get(&file)?).ok()?;
    let (mut values, mut pairs) = (BTreeSet::new(), BTreeSet::new());
    for line in text.trim_start_matches('\u{feff}').lines().skip(*titles.get(&*file)?) {
        let mut cells = line.split(';').skip(column);
        let Some(value) = cells.next().filter(|value| !value.is_empty()) else {
            continue;
        };
        values.insert(value.to_string());
        if let Some(third) = line.split(';').nth(2).filter(|third| !third.is_empty()) {
            pairs.insert(format!("{value}{third}"));
        }
    }
    Some([values, pairs])
}

fn usage(element: Element<'_>) -> Option<Usage> {
    match element.get("usage")? {
        "Mandatory" => Some(Usage::Mandatory),
        "Conditional" => Some(Usage::Conditional),
        "Forbidden" => Some(Usage::Forbidden),
        _ => Some(Usage::Optional),
    }
}

/// The formats by the position of their data type.
fn formats<'a>(types: Element<'a>, sources: Element<'a>) -> Result<HashMap<&'a str, Rc<Format>>> {
    let files: HashMap<_, _> = sources.list("datasources").map(|s| (s.id(), s)).collect();
    let mut formats = HashMap::new();
    for kind in types.list("datatypes") {
        let source = kind.get("regexp").filter(|source| !source.is_empty());
        let tables = kind.list("externalDataTables").map(|table| {
            let file = files.get(table.one("dataSource")?.id());
            Ok(file.context("unknown data source")?.text("filename")?.into())
        });
        let values = kind.list("values").map(|value| Ok(value.text("id")?.into()));
        let meanings = kind.list("values").map(|value| value.get("name").unwrap_or_default());
        let format = Format {
            nature: match kind.get("nature") {
                Some("Numeric") => Nature::Numeric,
                Some("Date") => Nature::Date,
                Some("Enumeration") => Nature::Enumeration,
                Some("ExternalReferential") => Nature::ExternalReferential,
                _ => Nature::Text,
            },
            pattern: source.map(full_pattern).transpose()?,
            min: kind.number("minLength").try_into()?,
            max: kind.number("maxLength").try_into()?,
            values: values.collect::<Result<_>>()?,
            meanings: meanings.map(|text| text.trim().into()).collect(),
            tables: tables.collect::<Result<_>>()?,
        };
        formats.insert(kind.id(), Rc::new(format));
    }
    Ok(formats)
}

/// Read the blocks below a message or a block, and the code of each EMF object.
/// Returns the blocks right below.
fn blocks<'a>(
    parent: Element<'a>,
    formats: &HashMap<&str, Rc<Format>>,
    blocks: &mut Blocks,
    ids: &mut HashMap<&'a str, String>,
) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let children = ["headerBlock", "children", "declarationBlock", "footerBlock"];
    let children = children.into_iter().flat_map(|name| parent.list(name));
    for (order, block) in children.enumerate() {
        let id = block.text("id")?;
        ids.insert(block.id(), id.into());
        let mut fields = BTreeMap::new();
        for field in block.list("fields") {
            let key = format!("{id}.{}", field.text("id")?);
            let format = formats.get(field.one("dataType")?.id());
            let spec = Spec {
                name: field.text("name")?.trim().into(),
                usage: usage(field).unwrap_or(Usage::Optional),
                format: format.context("unknown data type")?.clone(),
            };
            ids.insert(field.id(), key.clone());
            fields.insert(key, spec);
        }
        let children = self::blocks(block, formats, blocks, ids)?;
        found.push(id.into());
        let block = Block {
            name: block.text("name")?.trim().into(),
            parent: parent.text("id")?.into(),
            children,
            order,
            min: block.number("lowerBound").try_into()?,
            max: block.number("upperBound").try_into().ok(),
            forbidden: false,
            fields,
            rules: Vec::new(),
        };
        blocks.insert(id.into(), block);
    }
    // In the order of the reports.
    found.sort();
    Ok(found)
}

/// The spelling of the BAN report, used for diagnostics and inhibitions.
fn report_code(code: &str) -> &str {
    match code {
        "S21.G00.30.025/CCH -11" => "S21.G00.30.025/CCH-11",
        "S21.G00.30.029/CCH -11" => "S21.G00.30.029/CCH-11",
        "S21.G00.30.020/CCH14" => "S21.G00.30.020/CCH-14",
        "S21.G00.30_012_CSL_11" => "S21.G00.30.012/CSL-11",
        _ => code,
    }
}

/// The French text of a rule. DSN-Val stores a placeholder for some of them.
fn message(code: &str, rule: Element<'_>) -> Result<String> {
    let lines: Vec<_> = rule.text("message")?.lines().map(str::trim).collect();
    let text = lines.join("\n");
    Ok(match (java::message(code), text.trim()) {
        (Some(message), _) => message.into(),
        (None, text) if text.to_lowercase() == "valeurs autorisées" => {
            "La valeur n'est pas autorisée pour cette rubrique.".into()
        }
        (None, text) => text.into(),
    })
}

/// Whether DSN-Val runs a rule for at least one kind of declaration.
fn runs(code: &str, element: Element<'_>, edition: Edition) -> bool {
    // Only a function that nothing calls would schedule this one in 2026.
    let orphan = code == "S21.G00.11.024/CCH-11" && edition.name == "P26V01";
    element.get("criticity") != Some("Inactive") && !orphan
}

/// Read one rule, unless DSN-Val never runs it.
fn rule(
    edition: Edition,
    element: Element<'_>,
    language: &dsl::Language<'_>,
    ids: &HashMap<&str, String>,
) -> Result<Option<(String, Rule)>> {
    let code = report_code(element.text("name")?);
    if !runs(code, element, edition) {
        return Ok(None);
    }
    let subject = ids.get(element.one("subject")?.id());
    let subject = subject.context("unknown subject")?;
    let context = element.list("context").next();
    let context = context.and_then(|block| ids.get(block.id()));
    let owner = context.map_or(block_of(subject), String::as_str);
    let own = Path { from: None, up: 0, id: owner.into() };
    let (test, fields) = if let Some(test) = java::test(code) {
        (test, BTreeSet::new())
    } else if let Some(text) = java::expression(code) {
        // Run character checks even on values that failed a format check.
        let dsl::Parsed { expr, fields, .. } = language.parse(owner, subject, &text)?;
        (Test::Dsl { expr, operands: Vec::new() }, fields)
    } else if element.get("dslExpression") == Some("isInPeriodAttachement(S21.G00.78.005)") {
        (Test::Java("attachment_period"), BTreeSet::new())
    } else {
        let text = element.text("dslExpression").context("unknown Java rule")?;
        // DSN-Val requires the field at exactly 184 days, even though the
        // extracted expression uses a strict comparison.
        let text = match code {
            "S21.G00.40.082/CCH-12" => &text.replace("184) <", "184) <="),
            _ => text,
        };
        let dsl::Parsed { expr, operands, fields } = language.parse(owner, subject, text)?;
        (Test::Dsl { expr, operands }, fields)
    };
    let rule = Rule {
        code: code.into(),
        severity: match element.get("criticity") {
            Some("NotBlocking") => Severity::Warning,
            _ => Severity::Error,
        },
        message: message(code, element)?,
        subject: language.climb(&own, subject)?,
        fallback: language.fallback(&own, subject)?,
        fields,
        test,
    };
    Ok(Some((owner.into(), rule)))
}

/// Apply the changes that one kind of declaration makes to the norm.
fn profile(
    declaration: Element<'_>,
    base: &Blocks,
    ids: &HashMap<&str, String>,
    names: &HashMap<&str, &str>,
) -> Result<Profile> {
    let name = |element: Element<'_>| names.get(element.id()).context("unknown value").copied();
    let mut keys = Vec::new();
    for key in declaration.list("keyValues") {
        let field = ids.get(key.one("key")?.id()).context("unknown key")?;
        let values = key.list("value").map(|value| Ok(name(value)?.into()));
        keys.push((field.clone(), values.collect::<Result<_>>()?));
    }
    let mut blocks = base.clone();
    let mut inhibited = HashSet::new();
    for change in declaration.list("refinements") {
        for rule in change.list("inhibitedRules") {
            inhibited.insert(name(rule)?);
        }
        let target = change.list("field").chain(change.list("block")).next();
        let target = target.and_then(|target| ids.get(target.id()));
        let target = target.context("unknown target")?;
        let block = blocks.get_mut(block_of(target)).context("unknown block")?;
        if let Some(field) = block.fields.get_mut(target) {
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
            block.fields.iter().map(|(id, spec)| (id.clone(), (block.forbidden, spec.usage)))
        })
        .collect();
    for block in blocks.values_mut() {
        block.rules.retain_mut(|active| {
            let rule = &active.rule;
            let found = usages.get(&rule.subject.id).copied();
            let (forbidden, usage) = found.unwrap_or((false, Usage::Optional));
            active.if_absent = usage == Usage::Forbidden && matches!(rule.test, Test::Dsl { .. });
            // A forbidden block replaces every check on its fields, except
            // that its identifiers still collide.
            let covered = forbidden && !matches!(rule.test, Test::Unique);
            !covered && !inhibited.contains(rule.code.as_str())
        });
    }
    Ok(Profile { keys, blocks })
}

/// The files of the norm, which is a jar inside the official archive.
fn files(archive: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let jars = unpack(archive, |path| {
        path.starts_with("plugins/n4ds.dsn.p03v01.all_") && path.ends_with(".jar")
    })?;
    let jar = jars.values().next().context("this archive is not a DSN-Val release")?;
    // No rule reads the largest table.
    unpack(jar, |path| {
        path.ends_with(".saturne") || path.ends_with(".csv") && !path.contains("-EFE-")
    })
}

impl Norm {
    /// Read the official archive of an edition.
    pub fn load(edition: Edition, archive: &[u8]) -> Result<Self> {
        let files = files(archive)?;
        let open = |suffix: &str| {
            let name = format!("N4DS_bundle{suffix}.saturne");
            let file = files.get(&name).with_context(|| format!("no {name}"))?;
            emf::read(file).context(name)
        };
        let (standard, types) = (open("")?, open("DataTypes")?);
        let (sources, rules) = (open("DataSources")?, open("Rules")?);
        let root = standard.root()?;
        let release = root.text("description")?;
        ensure!(edition.release == release, "the archive holds DSN-Val {release}");

        let formats = formats(types.root()?, sources.root()?)?;
        let (mut base, mut ids) = (Blocks::new(), HashMap::new());
        blocks(root.one("message")?, &formats, &mut base, &mut ids)?;

        let mut titles = HashMap::new();
        for source in sources.root()?.list("datasources") {
            let lines = source.number("titleLineNumber").try_into().unwrap_or(0);
            titles.insert(source.text("filename")?, lines);
        }
        let (mut aliases, mut sets) = (HashMap::new(), HashMap::new());
        let mut tables = Tables::new();
        let elements = [&standard, &types, &sources, &rules];
        let elements = || elements.into_iter().flat_map(emf::File::elements);
        for alias in elements().flat_map(|element| element.list("aliases")) {
            let target = ids.get(alias.one("reference")?.id());
            let target = target.context("unknown alias target")?;
            aliases.insert(alias.text("name")?, target.as_str());
        }
        for definition in elements().flat_map(|element| element.list("macros")) {
            let name = definition.text("name")?;
            let text = definition.get("expression").unwrap_or_default();
            if let Some([values, pairs]) = table(text, &files, &titles) {
                tables.insert(name.into(), values);
                if name == "REF_IVO_COL1" {
                    // Independent membership would lose the row of each value.
                    tables.insert(dsl::PAIRS.into(), pairs);
                }
            } else if let Some(items) = set(text) {
                sets.insert(name, items);
            }
        }

        let language =
            dsl::Language { blocks: &base, aliases: &aliases, sets: &sets, tables: &tables };
        let mut found = Vec::new();
        let mut names = HashMap::new();
        for element in rules.root()?.list("rules") {
            let code = element.text("name")?;
            names.insert(element.id(), report_code(code));
            let rule = rule(edition, element, &language, &ids).with_context(|| code.to_string())?;
            found.extend(rule);
        }
        for (owner, rule) in found {
            let block = base.get_mut(&owner).context("unknown context")?;
            let rule = Rc::new(rule);
            let if_absent = false;
            block.rules.push(Active { rule, if_absent });
        }
        for value in types.root()?.list("datatypes").flat_map(|t| t.list("values")) {
            names.insert(value.id(), value.text("id")?);
        }
        let profiles = root.list("declarations");
        let profiles = profiles.map(|declaration| profile(declaration, &base, &ids, &names));
        Ok(Self {
            edition,
            allowed: full_pattern(root.text("allowedCharactersRegex")?)?,
            tables,
            profiles: profiles.collect::<Result<_>>()?,
            base,
        })
    }
}
