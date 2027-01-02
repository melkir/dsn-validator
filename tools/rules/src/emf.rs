//! Reader for the EMF binary files that hold the norm.
//!
//! The stream names each class and feature on first use but not the type of a
//! feature, so `shape` supplies it. An unknown feature is an error.
use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashMap, rc::Rc};

const SIGNATURE: &[u8] = b"\x89emf\n\r\x1a\n\x00";
/// How a feature is stored.
#[derive(Clone, Copy)]
enum Shape {
    Text,
    Number,
    Flag,
    One,
    Many,
}

enum Feature {
    Text(String),
    Number(i32),
    /// Contained or linked objects, as positions in the file.
    Objects(Vec<usize>),
}

struct Object {
    kind: String,
    id: String,
    features: Vec<(Rc<str>, Feature)>,
}

/// One file. The root is its first object.
pub struct File(Vec<Object>);

#[derive(Clone, Copy)]
pub struct Element<'a> {
    file: &'a File,
    object: &'a Object,
}

impl File {
    pub fn root(&self) -> Result<Element<'_>> {
        self.elements().next().context("empty EMF file")
    }

    pub fn elements(&self) -> impl Iterator<Item = Element<'_>> {
        self.0.iter().map(|object| Element { file: self, object })
    }
}

impl<'a> Element<'a> {
    /// The identifier of the object, also when it lives in another file.
    pub fn id(self) -> &'a str {
        &self.object.id
    }

    fn feature(self, name: &str) -> Option<&'a Feature> {
        let mut features = self.object.features.iter();
        features.find_map(|(key, feature)| (**key == *name).then_some(feature))
    }

    pub fn get(self, name: &str) -> Option<&'a str> {
        match self.feature(name)? {
            Feature::Text(text) => Some(text),
            Feature::Number(_) | Feature::Objects(_) => None,
        }
    }

    pub fn text(self, name: &str) -> Result<&'a str> {
        let text = self.get(name);
        text.with_context(|| format!("no {name} in {} {}", self.object.kind, self.id()))
    }

    /// EMF leaves out a number equal to its default, which is zero here.
    pub fn number(self, name: &str) -> i32 {
        match self.feature(name) {
            Some(Feature::Number(number)) => *number,
            _ => 0,
        }
    }

    pub fn list(self, name: &str) -> impl Iterator<Item = Element<'a>> + use<'a> {
        let positions = match self.feature(name) {
            Some(Feature::Objects(positions)) => positions.as_slice(),
            _ => &[],
        };
        let objects = positions.iter().filter_map(move |&at| self.file.0.get(at));
        objects.map(move |object| Element { object, ..self })
    }

    pub fn one(self, name: &str) -> Result<Element<'a>> {
        let first = self.list(name).next();
        first.with_context(|| format!("no {name} in {} {}", self.object.kind, self.id()))
    }
}

/// A feature by its package and its place there.
type Features = HashMap<(usize, usize), (Rc<str>, Shape)>;

#[derive(Default)]
struct Reader<'a> {
    rest: &'a [u8],
    packages: usize,
    files: usize,
    classes: Vec<String>,
    features: Features,
    objects: Vec<Object>,
}

pub fn read(data: &[u8]) -> Result<File> {
    let rest = data.strip_prefix(SIGNATURE).context("not an EMF file")?;
    let mut reader = Reader { rest, ..Reader::default() };
    reader.number()?;
    reader.object()?;
    for _ in 0..reader.count()? {
        let at = reader.count()?;
        let id = reader.string()?;
        reader.objects.get_mut(at).context("unknown object")?.id = id;
    }
    ensure!(reader.rest.is_empty(), "unread EMF data");
    Ok(File(reader.objects))
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, length: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.rest.split_at_checked(length).context("truncated")?;
        self.rest = rest;
        Ok(head)
    }

    /// The top two bits count the extra bytes. Zero encodes minus one.
    fn number(&mut self) -> Result<Option<usize>> {
        let first = self.bytes(1)?.iter().fold(0, |_, &byte| usize::from(byte));
        let extra = self.bytes(first >> 6)?.iter();
        let value = extra.fold(first & 63, |value, &byte| value << 8 | usize::from(byte));
        Ok(value.checked_sub(1))
    }

    fn count(&mut self) -> Result<usize> {
        self.number()?.context("missing number")
    }

    /// Latin-1 until a zero byte, then UTF-16 for the remaining characters.
    fn string(&mut self) -> Result<String> {
        let length = self.count()?;
        let latin = self.rest.iter().take(length).take_while(|&&byte| byte != 0);
        let head = latin.count();
        let mut text: String = self.bytes(head)?.iter().copied().map(char::from).collect();
        if head < length {
            self.bytes(1)?;
            let (units, _) = self.bytes(2 * (length - head))?.as_chunks::<2>();
            let units = units.iter().map(|&unit| u16::from_be_bytes(unit));
            text.extend(char::decode_utf16(units).collect::<Result<Vec<_>, _>>()?);
        }
        Ok(text)
    }

    /// A file, named in full only the first time, and an object in it.
    fn uri(&mut self) -> Result<String> {
        if self.count()? == self.files {
            self.files += 1;
            self.string()?;
        }
        self.string()
    }

    fn class(&mut self) -> Result<usize> {
        if self.count()? == self.packages {
            self.packages += 1;
            ensure!(self.packages == 1, "several metamodels");
            self.string()?;
            self.uri()?;
        }
        let class = self.count()?;
        if class == self.classes.len() {
            let name = self.string()?;
            self.classes.push(name);
        }
        Ok(class)
    }

    fn object(&mut self) -> Result<Option<usize>> {
        let Some(at) = self.number()? else {
            return Ok(None);
        };
        if at < self.objects.len() {
            return Ok(Some(at));
        }
        let class = self.class()?;
        let kind = self.classes.get(class).context("unknown class")?.clone();
        self.objects.push(Object { kind: kind.clone(), id: String::new(), features: Vec::new() });
        let mut features = Vec::new();
        // One ends the object, and zero says that it lives in another file.
        let id = loop {
            let code = match self.number()? {
                None => break self.uri()?,
                Some(0) => break String::new(),
                Some(code) => code,
            };
            let key = (class, code);
            let (name, shape) = if let Some(known) = self.features.get(&key) {
                known.clone()
            } else {
                let name = self.string()?;
                let new = (name.as_str().into(), shape(&kind, &name)?);
                self.features.insert(key, new.clone());
                new
            };
            features.push((name, self.feature(shape)?));
        };
        let object = self.objects.get_mut(at).context("unknown object")?;
        object.features = features;
        object.id = id;
        Ok(Some(at))
    }

    fn feature(&mut self, shape: Shape) -> Result<Feature> {
        Ok(match shape {
            Shape::Text => Feature::Text(self.string()?),
            Shape::Number => {
                let bytes = self.bytes(4)?.try_into()?;
                Feature::Number(i32::from_be_bytes(bytes))
            }
            // Nothing reads the flags.
            Shape::Flag => Feature::Number(self.bytes(1)?.len().try_into()?),
            Shape::One => Feature::Objects(self.object()?.into_iter().collect()),
            Shape::Many => {
                let count = self.count()?;
                let objects = (0..count).map(|_| self.object()).collect::<Result<Vec<_>>>()?;
                Feature::Objects(objects.into_iter().flatten().collect())
            }
        })
    }
}

fn shape(kind: &str, name: &str) -> Result<Shape> {
    // These hold an object in some classes, and a value elsewhere.
    if kind == "Standard" && matches!(name, "message" | "rules")
        || kind.ends_with("Refinement") && matches!(name, "lowerBound" | "upperBound")
    {
        return Ok(Shape::One);
    }
    Ok(match name {
        "configurations"
        | "headerBlock"
        | "footerBlock"
        | "declarationBlock"
        | "reportConfiguration"
        | "reference"
        | "key"
        | "field"
        | "block"
        | "context"
        | "subject"
        | "dataType"
        | "dataSource"
        | "dataTypes"
        | "dataSources" => Shape::One,
        "name"
        | "description"
        | "comment"
        | "id"
        | "longName"
        | "version"
        | "revision"
        | "allowedCharactersRegex"
        | "nameSpace"
        | "namespacePrefix"
        | "allowedBlockRegex"
        | "allowedFieldRegex"
        | "expression"
        | "signature"
        | "specification"
        | "message"
        | "dslExpression"
        | "ruleClass"
        | "regexp"
        | "filename"
        | "columnSeparator"
        | "columnId"
        | "serialisationHandler"
        | "usage"
        | "nature"
        | "criticity"
        | "type" => Shape::Text,
        "lowerBound" | "upperBound" | "minLength" | "maxLength" | "titleLineNumber"
        | "newBound" => Shape::Number,
        "declarationKey" | "useAnomalyCounter" | "strictSubContexts" | "useTotalAnomalyCounter" => {
            Shape::Flag
        }
        "aliases" | "macros" | "externalFunctions" | "declarations" | "keyValues"
        | "refinements" | "fields" | "children" | "fieldContexts" | "blockContexts" | "rules"
        | "datatypes" | "values" | "externalDataTables" | "datasources" | "value"
        | "inhibitedRules" => Shape::Many,
        _ => bail!("unknown feature {kind}.{name}"),
    })
}
