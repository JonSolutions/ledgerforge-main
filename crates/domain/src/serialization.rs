//! Canonical serde representations for domain values.
//!
//! Deserialization always calls the same parsers and constructors as normal
//! domain code. JSON and other serde inputs therefore cannot construct an
//! invalid identifier, bounded string, entity, or transaction.

use serde::de::Error as _;
use serde::ser::SerializeStruct as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::*;

macro_rules! string_value_serde {
    ($type:ty, $as_str:ident, $parse:path) => {
        impl Serialize for $type {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(self.$as_str())
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                $parse(&value).map_err(D::Error::custom)
            }
        }
    };
}

string_value_serde!(AccountCode, as_str, AccountCode::parse);
string_value_serde!(AccountName, as_str, AccountName::parse);
string_value_serde!(ActorId, as_str, ActorId::parse);
string_value_serde!(EventSummary, as_str, EventSummary::parse);
string_value_serde!(CurrencyCode, as_str, CurrencyCode::parse);
string_value_serde!(CurrencyName, as_str, CurrencyName::parse);

macro_rules! id_serde {
    ($($type:ty),+ $(,)?) => {$ (
        impl Serialize for $type {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                Self::parse(&value).map_err(D::Error::custom)
            }
        }
    )+};
}

id_serde!(
    AccountId,
    JournalTransactionId,
    PostingId,
    AccountingPeriodId,
    ReconciliationId,
    AuditEventId,
);

impl Serialize for CalendarDate {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&format!(
            "{:04}-{:02}-{:02}",
            self.year(),
            self.month(),
            self.day()
        ))
    }
}

impl<'de> Deserialize<'de> for CalendarDate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        let parts: Vec<_> = value.split('-').collect();
        if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
            return Err(D::Error::custom("date must use YYYY-MM-DD format"));
        }
        let year = parts[0].parse().map_err(D::Error::custom)?;
        let month = parts[1].parse().map_err(D::Error::custom)?;
        let day = parts[2].parse().map_err(D::Error::custom)?;
        CalendarDate::new(year, month, day).map_err(D::Error::custom)
    }
}

impl Serialize for Timestamp {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(self.unix_seconds())
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Timestamp::from_unix_seconds(u64::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

macro_rules! object_serialize {
    ($type:ty, $name:literal, $this:ident, {$($field:literal => $value:expr),+ $(,)?}) => {
        impl Serialize for $type {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where S: Serializer {
                let $this = self;
                let mut state = serializer.serialize_struct($name, object_serialize!(@count $($field),+))?;
                $(state.serialize_field($field, &$value)?;)+
                state.end()
            }
        }
    };
    (@count $($field:literal),+) => { <[()]>::len(&[$(object_serialize!(@one $field)),+]) };
    (@one $field:literal) => { () };
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoneyData {
    currency: CurrencyCode,
    minor_units: i64,
}
object_serialize!(Money, "Money", value, {"currency" => value.currency(), "minor_units" => value.minor_units()});
impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = MoneyData::deserialize(deserializer)?;
        Ok(Self::new(data.currency, data.minor_units))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PostingData {
    id: PostingId,
    account_id: AccountId,
    direction: DebitOrCredit,
    amount: Money,
}
object_serialize!(Posting, "Posting", value, {"id" => value.id(), "account_id" => value.account_id(), "direction" => value.direction(), "amount" => value.amount()});
impl<'de> Deserialize<'de> for Posting {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = PostingData::deserialize(deserializer)?;
        Self::new(data.id, data.account_id, data.direction, data.amount).map_err(D::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountData {
    id: AccountId,
    code: AccountCode,
    name: AccountName,
    kind: AccountKind,
    parent_id: Option<AccountId>,
}
object_serialize!(Account, "Account", value, {"id" => value.id(), "code" => value.code(), "name" => value.name(), "kind" => value.kind(), "parent_id" => value.parent_id()});
impl<'de> Deserialize<'de> for Account {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = AccountData::deserialize(deserializer)?;
        Self::new(data.id, data.code, data.name, data.kind, data.parent_id)
            .map_err(D::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CurrencyData {
    code: CurrencyCode,
    name: CurrencyName,
    minor_unit_scale: u8,
}
object_serialize!(Currency, "Currency", value, {"code" => value.code(), "name" => value.name(), "minor_unit_scale" => value.minor_unit_scale()});
impl<'de> Deserialize<'de> for Currency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = CurrencyData::deserialize(deserializer)?;
        Self::new(data.code, data.name, data.minor_unit_scale).map_err(D::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PeriodData {
    id: AccountingPeriodId,
    start: CalendarDate,
    end: CalendarDate,
    status: PeriodStatus,
}
object_serialize!(AccountingPeriod, "AccountingPeriod", value, {"id" => value.id(), "start" => value.start(), "end" => value.end(), "status" => value.status()});
impl<'de> Deserialize<'de> for AccountingPeriod {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = PeriodData::deserialize(deserializer)?;
        Self::new(data.id, data.start, data.end, data.status).map_err(D::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TransactionData {
    id: JournalTransactionId,
    postings: Vec<Posting>,
    status: JournalTransactionStatus,
    occurred_at: CalendarDate,
}
object_serialize!(JournalTransaction, "JournalTransaction", value, {"id" => value.id(), "postings" => value.postings(), "status" => value.status(), "occurred_at" => value.occurred_at()});
impl<'de> Deserialize<'de> for JournalTransaction {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = TransactionData::deserialize(deserializer)?;
        Self::new(data.id, data.postings, data.status, data.occurred_at).map_err(D::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconciliationData {
    id: ReconciliationId,
    account_id: AccountId,
    statement_balance: Money,
    as_of: CalendarDate,
    status: ReconciliationStatus,
}
object_serialize!(Reconciliation, "Reconciliation", value, {"id" => value.id(), "account_id" => value.account_id(), "statement_balance" => value.statement_balance(), "as_of" => value.as_of(), "status" => value.status()});
impl<'de> Deserialize<'de> for Reconciliation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = ReconciliationData::deserialize(deserializer)?;
        Ok(Self::new(
            data.id,
            data.account_id,
            data.statement_balance,
            data.as_of,
            data.status,
        ))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditEventData {
    id: AuditEventId,
    recorded_at: Timestamp,
    actor: ActorId,
    summary: EventSummary,
}
object_serialize!(AuditEvent, "AuditEvent", value, {"id" => value.id(), "recorded_at" => value.recorded_at(), "actor" => value.actor(), "summary" => value.summary()});
impl<'de> Deserialize<'de> for AuditEvent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = AuditEventData::deserialize(deserializer)?;
        Ok(Self::new(
            data.id,
            data.recorded_at,
            data.actor,
            data.summary,
        ))
    }
}
