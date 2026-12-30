// SPDX-License-Identifier: GPL-3.0-or-later

//! Conditions on networks, for filters and coloring rules.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use serde::{Deserialize, Serialize};

use crate::{Field, Kind, Row, Value, normalize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operator {
    Contains,
    DoesNotContain,
    StartsWith,
    Is,
    IsNot,
    Above,
    AtLeast,
    Below,
    AtMost,
    IsReported,
    IsNotReported,
}

impl Operator {
    /// The operators that make sense, the most useful one first.
    pub fn for_kind(kind: Kind) -> &'static [Self] {
        use Operator::*;
        match kind {
            Kind::Text => &[
                Contains,
                DoesNotContain,
                StartsWith,
                Is,
                IsNot,
                IsReported,
                IsNotReported,
            ],
            Kind::Choice => &[Is, IsNot, IsReported, IsNotReported],
            Kind::Number => &[
                Above,
                AtLeast,
                Below,
                AtMost,
                Is,
                IsNot,
                IsReported,
                IsNotReported,
            ],
            Kind::Flag => &[Is, IsReported, IsNotReported],
            Kind::Time => &[],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::DoesNotContain => "does not contain",
            Self::StartsWith => "starts with",
            Self::Is => "is",
            Self::IsNot => "is not",
            Self::Above => "above",
            Self::AtLeast => "at least",
            Self::Below => "below",
            Self::AtMost => "at most",
            Self::IsReported => "is reported",
            Self::IsNotReported => "is not reported",
        }
    }

    pub fn needs_operand(self) -> bool {
        !matches!(self, Self::IsReported | Self::IsNotReported)
    }

    fn is_negative(self) -> bool {
        matches!(self, Self::IsNot | Self::DoesNotContain)
    }
}

/// What a value is compared with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Operand {
    Flag(bool),
    Number(f64),
    Text(String),
}

/// A field, an operator and an operand that fit together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawCondition", into = "RawCondition")]
pub struct Condition {
    field: Field,
    operator: Operator,
    operand: Option<Operand>,
}

#[derive(Clone, Serialize, Deserialize)]
struct RawCondition {
    field: Field,
    operator: Operator,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Operand>,
}

impl From<Condition> for RawCondition {
    fn from(condition: Condition) -> Self {
        Self {
            field: condition.field,
            operator: condition.operator,
            value: condition.operand,
        }
    }
}

impl TryFrom<RawCondition> for Condition {
    type Error = &'static str;

    fn try_from(raw: RawCondition) -> Result<Self, Self::Error> {
        Self::new(raw.field, raw.operator, raw.value)
            .ok_or("the field, the operator and the value do not fit together")
    }
}

impl Condition {
    /// `None` if the parts do not fit together.
    pub fn new(field: Field, operator: Operator, operand: Option<Operand>) -> Option<Self> {
        let kind = field.kind();
        let fits = Operator::for_kind(kind).contains(&operator)
            && match (&operand, operator.needs_operand()) {
                (None, false) => true,
                (Some(Operand::Text(text)), true) => {
                    matches!(kind, Kind::Text | Kind::Choice) && !text.trim().is_empty()
                }
                (Some(Operand::Number(number)), true) => kind == Kind::Number && number.is_finite(),
                (Some(Operand::Flag(_)), true) => kind == Kind::Flag,
                _ => false,
            };
        fits.then_some(Self {
            field,
            operator,
            operand,
        })
    }

    pub fn field(&self) -> Field {
        self.field
    }

    pub fn operator(&self) -> Operator {
        self.operator
    }

    pub fn operand(&self) -> Option<&Operand> {
        self.operand.as_ref()
    }

    /// A value that is not reported fulfills only "is not", "does not
    /// contain" and "is not reported". Above all, it is never "below" a limit.
    fn matches(&self, row: &Row, offset_db: f64) -> bool {
        let Some(value) = self.field.value(row, offset_db) else {
            return self.operator == Operator::IsNotReported || self.operator.is_negative();
        };
        match (value, &self.operand) {
            (_, None) => self.operator == Operator::IsReported,
            (Value::Text(value), Some(Operand::Text(operand))) => {
                let value = normalize(&value);
                let mut operand = normalize(operand);
                if matches!(self.field, Field::Bssid | Field::MultiLinkDevice) {
                    operand = operand.replace('-', ":");
                }
                match self.operator {
                    Operator::Contains => value.contains(&operand),
                    Operator::DoesNotContain => !value.contains(&operand),
                    Operator::StartsWith => value.starts_with(&operand),
                    Operator::Is => value == operand,
                    Operator::IsNot => value != operand,
                    _ => false,
                }
            }
            (Value::Number(value), Some(Operand::Number(operand))) => {
                // Numbers are shown rounded. What looks like 30 must not be
                // above 30.
                let value = value.round();
                match self.operator {
                    Operator::Is => value == *operand,
                    Operator::IsNot => value != *operand,
                    Operator::Above => value > *operand,
                    Operator::AtLeast => value >= *operand,
                    Operator::Below => value < *operand,
                    Operator::AtMost => value <= *operand,
                    _ => false,
                }
            }
            (Value::Flag(value), Some(Operand::Flag(operand))) => value == *operand,
            _ => false,
        }
    }
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.field.title(), self.operator.name())?;
        match &self.operand {
            None => Ok(()),
            Some(Operand::Flag(true)) => f.write_str(" yes"),
            Some(Operand::Flag(false)) => f.write_str(" no"),
            Some(Operand::Text(text)) => write!(f, " “{text}”"),
            Some(Operand::Number(number)) => {
                write!(f, " {number}")?;
                match self.field.unit() {
                    Some(unit) => write!(f, " {unit}"),
                    None => Ok(()),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Match {
    All,
    Any,
}

/// One condition, or several joined by AND or OR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Filter {
    Group {
        #[serde(rename = "match")]
        mode: Match,
        conditions: Vec<Filter>,
    },
    Condition(Condition),
}

impl Filter {
    pub fn matches(&self, row: &Row, offset_db: f64) -> bool {
        match self {
            Self::Condition(condition) => condition.matches(row, offset_db),
            Self::Group { mode, conditions } => {
                let mut results = conditions.iter().map(|c| c.matches(row, offset_db));
                match mode {
                    Match::All => results.all(|r| r),
                    Match::Any => results.any(|r| r),
                }
            }
        }
    }

    /// The fields it looks at.
    pub fn fields(&self) -> BTreeSet<Field> {
        match self {
            Self::Condition(condition) => [condition.field].into(),
            Self::Group { conditions, .. } => conditions.iter().flat_map(Self::fields).collect(),
        }
    }

    /// The conditions, if they are one plain list. `None` with groups in
    /// groups.
    pub fn as_list(&self) -> Option<(Match, Vec<&Condition>)> {
        match self {
            Self::Condition(condition) => Some((Match::All, vec![condition])),
            Self::Group { mode, conditions } => {
                let conditions = conditions.iter().map(|c| match c {
                    Self::Condition(condition) => Some(condition),
                    Self::Group { .. } => None,
                });
                Some((*mode, conditions.collect::<Option<_>>()?))
            }
        }
    }
}

/// In words, for example `Channel above 11 and Band is “5 GHz”`.
impl fmt::Display for Filter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Condition(condition) => condition.fmt(f),
            Self::Group { mode, conditions } => {
                let word = match mode {
                    Match::All => " and ",
                    Match::Any => " or ",
                };
                for (index, condition) in conditions.iter().enumerate() {
                    if index > 0 {
                        f.write_str(word)?;
                    }
                    match condition {
                        Self::Group { conditions, .. } if conditions.len() > 1 => {
                            write!(f, "({condition})")?;
                        }
                        _ => condition.fmt(f)?,
                    }
                }
                Ok(())
            }
        }
    }
}

/// Values that were picked from a list. Several of one field are joined by
/// OR, different fields by AND.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuickFilters {
    picked: BTreeMap<Field, BTreeSet<Option<String>>>,
}

impl QuickFilters {
    pub const FIELDS: [Field; 4] = [
        Field::Band,
        Field::SecurityClass,
        Field::Generation,
        Field::Vendor,
    ];

    pub fn is_empty(&self) -> bool {
        self.picked.is_empty()
    }

    /// `None` as a value stands for "not reported".
    pub fn set(&mut self, field: Field, value: Option<String>, is_on: bool) {
        let values = self.picked.entry(field).or_default();
        if is_on {
            values.insert(value);
        } else {
            values.remove(&value);
        }
        if values.is_empty() {
            self.picked.remove(&field);
        }
    }

    pub fn contains(&self, field: Field, value: &Option<String>) -> bool {
        self.picked.get(&field).is_some_and(|v| v.contains(value))
    }

    pub fn picked(&self, field: Field) -> impl Iterator<Item = &Option<String>> {
        self.picked.get(&field).into_iter().flatten()
    }

    pub fn to_filter(&self) -> Filter {
        let any = |(field, values): (&Field, &BTreeSet<Option<String>>)| {
            let condition = |value: &Option<String>| {
                let (operator, operand) = match value {
                    Some(text) => (Operator::Is, Some(Operand::Text(text.clone()))),
                    None => (Operator::IsNotReported, None),
                };
                Condition::new(*field, operator, operand).map(Filter::Condition)
            };
            Filter::Group {
                mode: Match::Any,
                conditions: values.iter().filter_map(condition).collect(),
            }
        };
        Filter::Group {
            mode: Match::All,
            conditions: self.picked.iter().map(any).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::tests::row;

    fn text(text: &str) -> Option<Operand> {
        Some(Operand::Text(text.into()))
    }

    fn number(number: f64) -> Option<Operand> {
        Some(Operand::Number(number))
    }

    fn check(row: &Row, field: Field, operator: Operator, operand: Option<Operand>) -> bool {
        Condition::new(field, operator, operand)
            .unwrap()
            .matches(row, 0.0)
    }

    #[test]
    fn texts() {
        let row = row(1, "Café <b>Nord", -50);
        let is = |operator, operand| check(&row, Field::Name, operator, text(operand));
        assert!(is(Operator::Contains, "CAFÉ"));
        assert!(!is(Operator::DoesNotContain, "nord"));
        assert!(is(Operator::StartsWith, "caf"));
        assert!(!is(Operator::StartsWith, "nord"));
        assert!(is(Operator::Is, " café <b>nord "));
        assert!(is(Operator::IsNot, "café"));
        assert!(check(
            &row,
            Field::Bssid,
            Operator::StartsWith,
            text("02-00-5E")
        ));
    }

    #[test]
    fn ap_names() {
        let mut named = row(1, "x", -50);
        named.ap_name = Some("Hall 2".into());
        let is = |row: &Row, operator, operand| check(row, Field::ApName, operator, operand);
        assert!(is(&named, Operator::StartsWith, text("hall")));
        assert!(!is(&row(1, "Hall", -50), Operator::Contains, text("hall")));
        assert!(is(&row(1, "x", -50), Operator::IsNotReported, None));
    }

    #[test]
    fn numbers_are_compared_as_shown() {
        let mut row = row(1, "x", -50);
        row.utilization = Some(77); // 30.2 %
        let is = |operator, operand| check(&row, Field::ChannelUse, operator, number(operand));
        assert!(!is(Operator::Above, 30.0) && is(Operator::AtLeast, 30.0));
        assert!(!is(Operator::Below, 30.0) && is(Operator::AtMost, 30.0));
        assert!(is(Operator::Is, 30.0) && !is(Operator::IsNot, 30.0));
        assert!(is(Operator::Above, 29.0) && is(Operator::Below, 31.0));
    }

    #[test]
    fn the_offset_counts() {
        let row = row(1, "x", -62);
        let strong = Condition::new(Field::Signal, Operator::AtLeast, number(-60.0)).unwrap();
        assert!(!strong.matches(&row, 0.0) && strong.matches(&row, 2.0));
    }

    #[test]
    fn missing_values() {
        let mut row = row(1, "x", -50);
        row.utilization = None;
        for (operator, operand, expected) in [
            (Operator::Below, number(30.0), false),
            (Operator::AtMost, number(100.0), false),
            (Operator::Above, number(0.0), false),
            (Operator::Is, number(0.0), false),
            (Operator::IsNot, number(0.0), true),
            (Operator::IsReported, None, false),
            (Operator::IsNotReported, None, true),
        ] {
            let result = check(&row, Field::ChannelUse, operator, operand);
            assert_eq!(result, expected, "{operator:?}");
        }
        row.utilization = Some(0);
        assert!(check(&row, Field::ChannelUse, Operator::IsReported, None));
        assert!(!check(
            &row,
            Field::ChannelUse,
            Operator::IsNotReported,
            None
        ));
    }

    #[test]
    fn parts_must_fit() {
        let fits = |field, operator, operand| Condition::new(field, operator, operand).is_some();
        assert!(!fits(Field::Name, Operator::Above, number(1.0)));
        assert!(!fits(Field::Name, Operator::Is, number(1.0)));
        assert!(!fits(Field::Name, Operator::Contains, text("  ")));
        assert!(!fits(Field::Name, Operator::Contains, None));
        assert!(!fits(Field::Name, Operator::IsReported, text("x")));
        assert!(!fits(Field::Signal, Operator::Above, number(f64::NAN)));
        assert!(!fits(Field::Wps, Operator::Is, text("yes")));
        assert!(fits(Field::Wps, Operator::Is, Some(Operand::Flag(true))));
        assert!(!fits(Field::LastSeen, Operator::IsReported, None));
    }

    fn condition(field: Field, operator: Operator, operand: Option<Operand>) -> Filter {
        Filter::Condition(Condition::new(field, operator, operand).unwrap())
    }

    fn group(mode: Match, conditions: Vec<Filter>) -> Filter {
        Filter::Group { mode, conditions }
    }

    fn nested() -> Filter {
        group(
            Match::All,
            vec![
                group(
                    Match::Any,
                    vec![
                        condition(Field::Name, Operator::Contains, text("a")),
                        condition(Field::Signal, Operator::Above, number(-60.0)),
                    ],
                ),
                condition(Field::Hidden, Operator::Is, Some(Operand::Flag(false))),
            ],
        )
    }

    #[test]
    fn groups() {
        let filter = nested();
        assert!(filter.matches(&row(1, "a", -70), 0.0));
        assert!(filter.matches(&row(1, "b", -50), 0.0));
        assert!(!filter.matches(&row(1, "b", -70), 0.0));
        assert!(!filter.matches(&row(1, "", -50), 0.0));
        let fields = [Field::Name, Field::Signal, Field::Hidden];
        assert_eq!(filter.fields(), fields.into());
        assert_eq!(filter.as_list(), None);
        assert_eq!(
            filter.to_string(),
            "(Name contains “a” or Signal above -60 dBm) and Hidden is no"
        );
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct File {
        filter: Filter,
    }

    #[test]
    fn survives_toml() {
        let file = File { filter: nested() };
        let written = toml::to_string(&file).unwrap();
        assert_eq!(toml::from_str::<File>(&written).unwrap(), file);
        // By hand, a whole number is fine.
        let by_hand = r#"filter = { field = "channel-use", operator = "above", value = 30 }"#;
        assert_eq!(
            toml::from_str::<File>(by_hand).unwrap().filter,
            condition(Field::ChannelUse, Operator::Above, number(30.0))
        );
        for wrong in [
            r#"filter = { field = "nonsense", operator = "is", value = 1 }"#,
            r#"filter = { field = "name", operator = "above", value = 30 }"#,
            r#"filter = { field = "signal", operator = "above", value = nan }"#,
            r#"filter = { match = "some", conditions = [] }"#,
        ] {
            assert!(toml::from_str::<File>(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn every_field_survives_toml() {
        for field in Field::ALL {
            if field.kind() != Kind::Time {
                let file = File {
                    filter: condition(field, Operator::IsReported, None),
                };
                let written = toml::to_string(&file).unwrap();
                assert_eq!(toml::from_str::<File>(&written).unwrap(), file);
            }
        }
    }

    #[test]
    fn quick_filters() {
        let mut quick = QuickFilters::default();
        let mut unknown = row(1, "a", -50);
        unknown.vendor = None;
        let known = row(2, "b", -50);
        let matches = |quick: &QuickFilters, row| quick.to_filter().matches(row, 0.0);
        assert!(matches(&quick, &known), "nothing picked");

        quick.set(Field::Band, Some("2.4 GHz".into()), true);
        assert!(!matches(&quick, &known));
        quick.set(Field::Band, Some("5 GHz".into()), true);
        assert!(matches(&quick, &known), "either band");
        quick.set(Field::Vendor, None, true);
        assert!(!matches(&quick, &known) && matches(&quick, &unknown));
        quick.set(Field::Vendor, None, false);
        assert!(matches(&quick, &known));
        assert!(quick.contains(Field::Band, &Some("5 GHz".into())));
        quick.set(Field::Band, Some("5 GHz".into()), false);
        quick.set(Field::Band, Some("2.4 GHz".into()), false);
        assert!(quick.is_empty());
    }
}
