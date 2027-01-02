//! Rules that DSN-Val writes in Java rather than in the language of the norm.
use crate::model::{
    Fund::{General, Special},
    Native,
    Period::{Monthly, Termination},
    Test,
};

/// Which code of the engine tests a rule.
pub fn test(code: &str) -> Option<Test> {
    Some(Test::Native(match code {
        "S21.G00.30.001/CCH-14"
        | "S21.G00.30.020/CCH-14"
        | "S89.G00.91.001/CCH-13"
        | "S89.G00.91.021/CCH-14" => return Some(Test::Unique),
        "S21.G00.40.011/CCH-15" => Native::Activity,
        "S21.G00.41.001/CCH-13" => Native::SingleChange,
        "S21.G00.41.028/CCH-11" => Native::ChangeDepth,
        "S21.G00.50.001/CCH-14" => Native::PaymentMonth,
        "S21.G00.51.011/CCH-11" => Native::PayKinds,
        "S21.G00.78.001/CCH-11" => Native::Base(Monthly, Special),
        "S21.G00.78.001/CCH-24" => Native::Base(Monthly, General),
        "S21.G00.78.001/CCH-25" => Native::Base(Termination, Special),
        "S21.G00.78.001/CCH-26" => Native::Base(Termination, General),
        "S90.G00.90.001/CST-11" => Native::FieldTotal,
        "S90.G00.90.002/CST-11" => Native::DeclarationTotal,
        _ => return None,
    }))
}

/// The predicate that a rule named FIELD/CSL-11 applies to its field.
fn characters(code: &str) -> Option<&'static str> {
    let field = code.strip_suffix("/CSL-11")?;
    Some(match (field.get(..10)?, field.get(11..)?) {
        ("S10.G00.02", "004")
        | ("S20.G00.07", "003")
        | ("S21.G00.30", "018")
        | ("S89.G00.91", "015") => "isEmail",
        ("S21.G00.30" | "S89.G00.91", "002" | "003")
        | ("S21.G00.31", "009")
        | ("S89.G00.32", "002") => "isSurname",
        ("S21.G00.30" | "S89.G00.91", "004") | ("S21.G00.31", "010") | ("S89.G00.32", "003") => {
            "isGivenName"
        }
        ("S10.G00.02", "002") | ("S20.G00.07", "001") => "isContact",
        ("S10.G00.01" | "S21.G00.06", "005") | ("S21.G00.11", "004") | ("S21.G00.30", "009") => {
            "isPostalCode"
        }
        ("S10.G00.01", "004" | "006" | "008" | "009" | "010")
        | ("S21.G00.06", "004" | "006" | "007" | "008" | "011")
        | ("S21.G00.11", "003" | "005" | "006" | "007" | "016")
        | ("S21.G00.30", "007" | "008" | "010" | "012" | "016" | "017")
        | ("S21.G00.85", "003" | "005" | "007" | "008" | "009")
        | ("S89.G00.32", "007" | "008" | "010" | "014")
        | ("S89.G00.91", "008" | "010" | "012" | "013" | "014") => "isAddress",
        _ => return None,
    })
}

/// The Java rules that the language of the norm could have expressed.
pub fn expression(code: &str) -> Option<String> {
    characters(code).map(|predicate| format!("{predicate}($rub)"))
}

/// DSN-Val stores a placeholder for these rules and builds the text in Java.
pub fn message(code: &str) -> Option<&'static str> {
    Some(match (code, characters(code)) {
        ("S90.G00.90.001/CST-11", _) => {
            "Le nombre de rubriques déclaré ne correspond pas au contenu de l'envoi."
        }
        ("S90.G00.90.002/CST-11", _) => {
            "Le nombre de déclarations déclaré ne correspond pas au contenu de l'envoi."
        }
        (_, Some("isEmail")) => "L'adresse électronique est invalide.",
        (_, Some("isSurname")) => {
            "Le nom contient des caractères ou une ponctuation non autorisés."
        }
        (_, Some("isGivenName")) => {
            "Le prénom contient des caractères ou une ponctuation non autorisés."
        }
        (_, Some("isContact")) => {
            "Le nom du contact contient des caractères ou une ponctuation non autorisés."
        }
        (_, Some("isPostalCode")) => "Le code postal est invalide.",
        (_, Some(_)) => "L'adresse contient des caractères ou une ponctuation non autorisés.",
        _ => return None,
    })
}
