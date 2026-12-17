//! Pet adoption profile, condition rules and classification.
//!
//! This module is completely independent from the goods market pipeline:
//! pets never become market observations and never use price medians.

use std::collections::BTreeSet;

use chrono::{DateTime, Duration, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::listing::{Listing, PriceType};

pub const PET_CATEGORIES: [i64; 2] = [65, 256];
pub const PET_PAGE_LIMIT: u32 = 4;
pub const PET_RESULT_TTL_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactState {
    Confirmed,
    Denied,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PetFact {
    #[serde(default)]
    pub state: FactState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

impl PetFact {
    fn confirmed(value: impl Into<String>, quote: Option<String>) -> Self {
        let value = value.into();
        Self {
            state: FactState::Confirmed,
            quote: quote.or_else(|| Some(value.clone())),
            value: Some(value),
        }
    }

    fn denied(value: impl Into<String>, quote: Option<String>) -> Self {
        let value = value.into();
        Self {
            state: FactState::Denied,
            quote: quote.or_else(|| Some(value.clone())),
            value: Some(value),
        }
    }

    fn unknown_with(value: impl Into<String>, quote: Option<String>) -> Self {
        let value = value.into();
        Self {
            state: FactState::Unknown,
            quote: quote.or_else(|| Some(value.clone())),
            value: Some(value),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PetQuote {
    pub field: String,
    pub quote: String,
}

/// Structured profile extracted only from the listing text/attributes.
/// The model must not invent traits that are not present in the source.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PetProfile {
    pub species: PetFact,
    pub name: PetFact,
    pub sex: PetFact,
    pub age: PetFact,
    pub age_months: Option<u32>,
    pub color: PetFact,
    pub breed: PetFact,
    pub litter_trained: PetFact,
    pub scratching_post: PetFact,
    pub neutered: PetFact,
    pub vaccinated: PetFact,
    pub parasites_treated: PetFact,
    pub passport: PetFact,
    pub temperament: PetFact,
    pub health: PetFact,
    pub food_care: PetFact,
    pub reason: PetFact,
    pub multiple_pets: PetFact,
    pub district: PetFact,
    pub handover: PetFact,
    pub delivery: PetFact,
    #[serde(default)]
    pub quotes: Vec<PetQuote>,
    #[serde(default)]
    pub missing_info: Vec<String>,
}

/// Personal pet search preferences. Defaults match the product brief:
/// Almaty without suburbs, cats of any age/sex/breed, free only, litter
/// training required, neuter/vaccines shown but not required, last 7 days,
/// one-off search and no Telegram notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PetFilters {
    pub city: String,
    pub include_suburbs: bool,
    pub species: String,
    pub sex: Option<String>,
    pub age_group: Option<String>,
    pub breed: Option<String>,
    pub price: String,
    pub require_litter_trained: bool,
    pub require_neutered: bool,
    pub require_vaccinated: bool,
    pub max_age_days: u32,
    pub notifications: bool,
}

impl Default for PetFilters {
    fn default() -> Self {
        Self {
            city: "Алматы".into(),
            include_suburbs: false,
            species: "cat".into(),
            sex: None,
            age_group: None,
            breed: None,
            price: "free".into(),
            require_litter_trained: true,
            require_neutered: false,
            require_vaccinated: false,
            max_age_days: 7,
            notifications: false,
        }
    }
}

impl PetFilters {
    pub fn validate(&self) -> Result<(), String> {
        if self.city.trim().is_empty() || self.city.chars().count() > 120 {
            return Err("city должен быть от 1 до 120 символов".into());
        }
        if !matches!(
            self.species.trim().to_lowercase().as_str(),
            "cat" | "кот" | "кошка"
        ) {
            return Err("Режим питомцев поддерживает поиск кошек".into());
        }
        if let Some(sex) = &self.sex
            && !sex.trim().is_empty()
            && !matches!(
                sex.trim().to_lowercase().as_str(),
                "male" | "female" | "any"
            )
        {
            return Err("sex должен быть male, female, any или пустым".into());
        }
        if let Some(age) = &self.age_group
            && !age.trim().is_empty()
            && !matches!(
                age.trim().to_lowercase().as_str(),
                "kitten" | "adult" | "senior" | "any"
            )
        {
            return Err("age_group должен быть kitten, adult, senior, any или пустым".into());
        }
        if self.price.trim().to_lowercase() != "free" {
            return Err("Режим питомцев ищет только бесплатную отдачу".into());
        }
        if !(1..=90).contains(&self.max_age_days) {
            return Err("max_age_days должен быть от 1 до 90".into());
        }
        Ok(())
    }

    pub fn normalized_sex(&self) -> Option<String> {
        self.sex
            .as_deref()
            .map(|value| value.trim().to_lowercase())
            .filter(|value| matches!(value.as_str(), "male" | "female"))
    }

    pub fn normalized_age_group(&self) -> Option<String> {
        self.age_group
            .as_deref()
            .map(|value| value.trim().to_lowercase())
            .filter(|value| matches!(value.as_str(), "kitten" | "adult" | "senior"))
    }

    pub fn normalized_breed(&self) -> Option<String> {
        self.breed
            .as_deref()
            .map(|value| value.trim().to_lowercase())
            .filter(|value| !value.is_empty() && value != "any" && value != "любая")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PetClassification {
    /// `suitable`, `clarify` or `excluded`.
    pub decision: String,
    pub reasons: Vec<String>,
    pub handover_positive: bool,
    pub free: bool,
    pub litter: String,
    pub city_ok: bool,
    pub suburb: bool,
    pub cat: bool,
}

impl PetClassification {
    pub fn excluded(&self) -> bool {
        self.decision == "excluded"
    }
}

fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for character in text.chars() {
        match character {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(character),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn lower_normalized(text: &str) -> String {
    clean_text(text)
        .to_lowercase()
        .replace('ё', "е")
        .replace(['\u{00a0}', '\u{202f}'], " ")
}

fn snippet(text: &str, start: usize, end: usize) -> String {
    let mut left = start;
    let mut count = 0usize;
    for (index, _) in text[..start].char_indices().rev() {
        left = index;
        count += 1;
        if count >= 72 {
            break;
        }
    }
    let mut right = end;
    count = 0;
    for (offset, character) in text[end..].char_indices() {
        right = end + offset + character.len_utf8();
        count += 1;
        if count >= 72 {
            break;
        }
    }
    text[left..right].trim().to_string()
}

fn has_pattern(text: &str, patterns: &[&str]) -> Option<String> {
    patterns
        .iter()
        .find(|pattern| text.contains(**pattern))
        .map(|pattern| (*pattern).to_string())
}

fn sentence_quote(text: &str, pattern: &str) -> Option<String> {
    let index = text.find(pattern)?;
    let start = text[..index]
        .rfind(['.', '!', '?', '\n', ';'])
        .map(|position| position + 1)
        .unwrap_or(0);
    let end = text[index..]
        .find(['.', '!', '?', '\n', ';'])
        .map(|position| index + position + 1)
        .unwrap_or(text.len());
    Some(text[start..end].trim().chars().take(220).collect())
}

static CAT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:^|[^a-zа-я])(?:кот(?:а|у|ом|е|ы|ов|ик[а-я]*|ишк[а-я]*|ище|ен[а-я]*|ят[а-я]*)?|кош[а-я]{0,2}к[а-я]*|кошеньк[а-я]*|кошонк[а-я]*|кис[ауы]?|киск[а-я]*|кисоньк[а-я]*|мурлык[а-я]*|мурчик[а-я]*|мысы[қк][а-яқғңөұүһі]*|cat|kitten)(?:$|[^a-zа-я])")
        .expect("valid cat regex")
});
static DOG_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:^|[^a-zа-я])(?:собак[а-я]*|собач[а-я]*|пес|пса|псу|псом|псе|псы|псов|щенок|щенк[а-я]*|щенят[а-я]*|лабрадор[а-я]*|овчарк[а-я]*|хаски|такс[аыу]|чихуахуа|спаниел[а-я]*|терьер[а-я]*|пудел[а-я]*|джек[\s-]?рассел[а-я]*|кобел[а-я]*|сук[аи]|лайк[аи]?|алабай|боксер|бигл[а-я]*|шпиц|корги|доберман|ротвейлер|йорк[а-я]*|мопс|далматин|бульдог|питбул[а-я]*|ретривер|колли|шелти|левретк|гонч[а-я]*|dog|puppy)(?:$|[^a-zа-я])")
        .expect("valid dog regex")
});
static OTHER_SPECIES_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:^|[^a-zа-я])(?:попуга[а-я]*|птиц[а-я]*|канарейк[а-я]*|хомяк[а-я]*|кролик[а-я]*|черепах(?:а|у|и|е|ой|ам|ами)?|крыс(?:а|у|ы|ой|ам|ами)|шиншилл[а-я]*|ежик|корова|коров[а-я]*|лошад[а-я]*|коз[а-я]*|овец|овц[а-я]*|куриц[а-я]*|утк[а-я]*)(?:$|[^a-zа-я])")
        .expect("valid other species regex")
});

fn species_of_text(text: &str) -> Option<&'static str> {
    if CAT_RE.is_match(text) {
        return Some("cat");
    }
    if DOG_RE.is_match(text) {
        return Some("dog");
    }
    if OTHER_SPECIES_RE.is_match(text) {
        return Some("other");
    }
    None
}

fn extract_species(title_lower: &str, lowered: &str, category_id: Option<i64>) -> PetFact {
    // The title names the animal being offered. Descriptions often mention
    // dogs/cats as friends ("ладит с кошками"), so for a title without an
    // explicit animal the most frequently mentioned species wins. The OLX
    // leaf category is the final fallback: cat ads often say only "девочка"
    // or "пушистик" without spelling "кошка".
    let title_species = species_of_text(title_lower);
    let mut species = if title_species.is_some() {
        title_species
    } else if category_id == Some(64) {
        // Dog leaf category: descriptions often say "ладит с кошками".
        Some("dog")
    } else if category_id == Some(65) {
        // Cat leaf category: many owners write only "пушистик" or "девочка".
        Some("cat")
    } else {
        let cat_count = CAT_RE.find_iter(lowered).count();
        let dog_count = DOG_RE.find_iter(lowered).count();
        let other_count = OTHER_SPECIES_RE.find_iter(lowered).count();
        if cat_count > 0 && cat_count >= dog_count && cat_count >= other_count {
            Some("cat")
        } else if dog_count > 0 && dog_count >= other_count {
            Some("dog")
        } else if other_count > 0 {
            Some("other")
        } else {
            category_id.map(|_| "other")
        }
    };
    // "Котята и щенок" in the title is still relevant to cat search.
    if title_species.is_some() && CAT_RE.is_match(title_lower) && DOG_RE.is_match(title_lower) {
        species = Some("cat");
    }
    let Some(kind) = species else {
        return PetFact::default();
    };
    let regex = match kind {
        "cat" => &*CAT_RE,
        "dog" => &*DOG_RE,
        _ => &*OTHER_SPECIES_RE,
    };
    if let Some(matched) = regex.find(lowered) {
        PetFact::confirmed(kind, Some(snippet(lowered, matched.start(), matched.end())))
    } else {
        PetFact::confirmed(kind, Some(kind.to_string()))
    }
}

static NAME_EXPLICIT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:[Зз]овут|[Кк]личка|[Ии]мя|[Пп]о\s+кличке|[Зз]накомьтесь,?\s+это)\s*[:\-–—]?\s*([А-ЯЁA-Z][а-яёa-z\-]{1,20})")
        .expect("valid name regex")
});
static NAME_ANIMAL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?:[Кк]ош(?:ка|ечка|ку)|[Кк]отик|[Кк]от|[Кк]от[её]нок)\s+([А-ЯЁA-Z][а-яёa-z\-]{1,20})",
    )
    .expect("valid animal name regex")
});

const NAME_STOPWORDS: &[&str] = &[
    "ищет",
    "ищут",
    "ищем",
    "дом",
    "семью",
    "руки",
    "добрые",
    "хорошие",
    "срочно",
    "отдам",
    "отдаем",
    "отдадим",
    "возьмите",
    "мальчик",
    "девочка",
    "малыш",
    "малышка",
    "красивая",
    "красивый",
    "милый",
    "милая",
    "домашняя",
    "домашний",
    "возраст",
    "около",
    "примерно",
    "подобрали",
    "нашли",
    "найден",
    "найдена",
    "потерялся",
    "потерялась",
    "пропал",
    "пропала",
];

fn extract_name(cleaned_original: &str) -> PetFact {
    for regex in [&*NAME_EXPLICIT_RE, &*NAME_ANIMAL_RE] {
        if let Some(captures) = regex.captures(cleaned_original)
            && let Some(victim) = captures.get(1)
        {
            let name = victim.as_str().trim();
            let lowered = name.to_lowercase();
            if name.chars().count() >= 2 && !NAME_STOPWORDS.contains(&lowered.as_str()) {
                return PetFact::confirmed(
                    name,
                    Some(snippet(cleaned_original, victim.start(), victim.end())),
                );
            }
        }
    }
    PetFact::default()
}

static MALE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:^|[^а-я])(?:кот(?:а|у|ом|е|ы|ов)?|котик[а-я]*|котишк[а-я]*|котище|мальчик[а-я]*|пацан[а-я]*|самец|мужской\s+пол|кастрирован[а-я]*)(?:$|[^а-я])")
        .expect("valid male regex")
});
static FEMALE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:^|[^а-я])(?:кош(?:ка|ки|ку|ке|кой|ек)|кошечк[а-я]*|кошеньк[а-я]*|девочк[а-я]*|девчонк[а-я]*|девул[а-я]*|самочк[а-я]*|самка|женский\s+пол|стерилизован[а-я]*|беременн[а-я]*|родила)(?:$|[^а-я])")
        .expect("valid female regex")
});
static SEX_UNKNOWN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)пол\s+(?:не\s+известен|неизвестен|не\s+указан)")
        .expect("valid sex unknown regex")
});

fn extract_sex(lowered: &str) -> PetFact {
    if let Some(matched) = SEX_UNKNOWN_RE.find(lowered) {
        return PetFact::unknown_with(
            "unknown",
            Some(snippet(lowered, matched.start(), matched.end())),
        );
    }
    let male = MALE_RE.find(lowered);
    let female = FEMALE_RE.find(lowered);
    match (male, female) {
        (Some(male), None) => {
            PetFact::confirmed("male", Some(snippet(lowered, male.start(), male.end())))
        }
        (None, Some(female)) => PetFact::confirmed(
            "female",
            Some(snippet(lowered, female.start(), female.end())),
        ),
        (Some(male), Some(_)) => {
            PetFact::unknown_with("mixed", Some(snippet(lowered, male.start(), male.end())))
        }
        (None, None) => PetFact::default(),
    }
}

static AGE_YEARS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(\d{1,2}(?:[.,]\d)?)\s*(?:год(?:а|ик[а-я]*)?|лет|г\.?)(?:$|[^а-я])")
        .expect("valid age years regex")
});
static AGE_MONTHS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(\d{1,2}(?:[.,]\d)?)\s*(?:мес(?:яц[а-я]*)?|м\.?)(?:$|[^а-я])")
        .expect("valid age months regex")
});

fn extract_age(lowered: &str) -> (PetFact, Option<u32>) {
    if lowered.contains("полтора года") || lowered.contains("полтора годика")
    {
        return (
            PetFact::confirmed("1,5 года", Some("полтора года".into())),
            Some(18),
        );
    }
    if lowered.contains("полгода") || lowered.contains("пол года") || lowered.contains("пол-года")
    {
        return (
            PetFact::confirmed("полгода", Some("полгода".into())),
            Some(6),
        );
    }
    let years = AGE_YEARS_RE.captures(lowered).and_then(|captures| {
        let value: f32 = captures[1].replace(',', ".").parse().ok()?;
        (value > 0.0 && value < 35.0).then_some((
            value,
            captures.get(0).expect("whole match").start(),
            captures.get(0).expect("whole match").end(),
        ))
    });
    let months = AGE_MONTHS_RE.captures(lowered).and_then(|captures| {
        let value: f32 = captures[1].replace(',', ".").parse().ok()?;
        (value > 0.0 && value < 60.0).then_some((
            value,
            captures.get(0).expect("whole match").start(),
            captures.get(0).expect("whole match").end(),
        ))
    });
    if let Some((year_value, start, end)) = years {
        let total_months = (year_value * 12.0).round() as u32
            + months
                .as_ref()
                .map(|(month_value, _, _)| month_value.round() as u32)
                .unwrap_or(0);
        let matched: String = lowered[..]
            .get(start..end)
            .unwrap_or_default()
            .trim()
            .trim_matches(|character: char| !character.is_alphanumeric())
            .to_string();
        return (
            PetFact::confirmed(matched, Some(snippet(lowered, start, end))),
            Some(total_months),
        );
    }
    if let Some((month_value, start, end)) = months {
        let matched: String = lowered[..]
            .get(start..end)
            .unwrap_or_default()
            .trim()
            .trim_matches(|character: char| !character.is_alphanumeric())
            .to_string();
        return (
            PetFact::confirmed(matched, Some(snippet(lowered, start, end))),
            Some(month_value.round() as u32),
        );
    }
    if let Some(sample) = has_pattern(
        lowered,
        &[
            "котенок",
            "котенка",
            "котята",
            "котят",
            "малыш",
            "малыши",
            "малышка",
            "малышка",
        ],
    ) {
        let months = (sample.contains("котят") || sample.contains("малыш")).then_some(6);
        return (
            PetFact::confirmed(sample.clone(), sentence_quote(lowered, &sample)),
            months,
        );
    }
    if let Some(sample) = has_pattern(
        lowered,
        &[
            "пожилой",
            "пожилая",
            "старенький",
            "старенькая",
            "престарелый",
        ],
    ) {
        return (
            PetFact::confirmed(sample.clone(), sentence_quote(lowered, &sample)),
            Some(120),
        );
    }
    if let Some(sample) = has_pattern(lowered, &["взрослый", "взрослая", "взрослое"])
    {
        return (
            PetFact::confirmed(sample.clone(), sentence_quote(lowered, &sample)),
            Some(36),
        );
    }
    (PetFact::default(), None)
}

const COLOR_TERMS: &[(&str, &[&str])] = &[
    (
        "рыжий",
        &[
            "рыжий",
            "рыжая",
            "рыжее",
            "рыжие",
            "рыжего",
            "рыжей",
            "рыжую",
            "рыжик",
            "рыженьк",
        ],
    ),
    (
        "серый",
        &[
            "серый",
            "серая",
            "серое",
            "серые",
            "серого",
            "серой",
            "серую",
            "сереньк",
        ],
    ),
    (
        "черный",
        &[
            "черный",
            "черная",
            "черное",
            "черные",
            "черного",
            "черной",
            "черную",
            "черненьк",
            "черно-бел",
        ],
    ),
    (
        "белый",
        &[
            "белый",
            "белая",
            "белое",
            "белые",
            "белого",
            "белой",
            "белую",
            "беленьк",
            "бело-",
        ],
    ),
    (
        "голубой",
        &[
            "голубой",
            "голубая",
            "голубое",
            "голубые",
            "голубого",
            "голубой",
        ],
    ),
    ("дымчатый", &["дымчат"]),
    ("трехцветный", &["трехцвет"]),
    ("черепаховый", &["черепах"]),
    ("полосатый", &["полосат", "табби"]),
    ("мраморный", &["мраморн"]),
    ("кремовый", &["кремов"]),
    ("бежевый", &["бежев"]),
    ("коричневый", &["коричнев"]),
    ("биколор", &["биколор"]),
    ("колорпоинт", &["колорпоинт"]),
    ("шоколадный", &["шоколадн"]),
    ("палевый", &["палев"]),
];

fn extract_color(lowered: &str) -> PetFact {
    if let Some(sample) = has_pattern(lowered, &["окрас", "окраса", "масть"])
        && let Some(quote) = sentence_quote(lowered, &sample)
    {
        let explicit = Regex::new(r"(?i)(?:окрас[а-я]*|масть)\s*[:\-]?\s*([^.,;!?]{2,45})")
            .ok()
            .and_then(|regex| regex.captures(lowered))
            .map(|captures| captures[1].trim().to_string());
        if let Some(value) = explicit {
            return PetFact::confirmed(value, Some(quote));
        }
    }
    let mut colors = Vec::new();
    for (label, forms) in COLOR_TERMS {
        if forms.iter().any(|form| lowered.contains(form))
            && !colors.iter().any(|existing| existing == label)
        {
            colors.push((*label).to_string());
        }
    }
    if colors.is_empty() {
        return PetFact::default();
    }
    let value = colors.join(", ");
    let quote = forms_quote(lowered, COLOR_TERMS);
    PetFact::confirmed(value, quote)
}

fn forms_quote(lowered: &str, terms: &[(&str, &[&str])]) -> Option<String> {
    for (_, forms) in terms {
        for form in *forms {
            if let Some(index) = lowered.find(form) {
                return Some(snippet(lowered, index, index + form.len()));
            }
        }
    }
    None
}

const BREED_TERMS: &[(&str, &[&str])] = &[
    ("британская", &["британ", "британец", "британка"]),
    (
        "шотландская",
        &["шотланд", "скоттиш", "скоттиш-страйт", "скоттиш-фолд"],
    ),
    ("сфинкс", &["сфинкс", "сфинкса"]),
    ("мейн-кун", &["мейн-кун", "мейн кун", "мейнкун"]),
    ("бенгальская", &["бенгал"]),
    ("абиссинская", &["абиссин"]),
    ("персидская", &["персид"]),
    ("сибирская", &["сибир"]),
    ("сиамская", &["сиам"]),
    ("ориентальная", &["ориентал"]),
    ("норвежская лесная", &["норвеж"]),
    ("курильский бобтейл", &["куриль", "бобтейл"]),
    ("манчкин", &["манчкин"]),
    ("рэгдолл", &["рэгдолл"]),
    ("бурманская", &["бурман"]),
    ("экзотическая", &["экзот"]),
    ("турецкая ангора", &["ангора", "туруцк", "турецк"]),
    ("девон-рекс", &["девон"]),
    ("корниш-рекс", &["корниш"]),
    ("бомбейская", &["бомбей"]),
    ("тайская", &["тайск"]),
    (
        "домашняя",
        &[
            "беспород",
            "дворян",
            "дворняж",
            "метис",
            "смешан",
            "домашняя кошка",
            "домашний кот",
            "домашнего кота",
        ],
    ),
    ("породистая", &["породист"]),
];

fn extract_breed(lowered: &str) -> PetFact {
    if let Some(captures) =
        Regex::new(r"(?i)(?:порода|породы|породу|породой)\s*[:\-]?\s*([^.,;!?]{2,45})")
            .ok()
            .and_then(|regex| regex.captures(lowered))
    {
        let value = captures[1].trim().to_string();
        if !value.is_empty() {
            return PetFact::confirmed(value, sentence_quote(lowered, "пород"));
        }
    }
    let mut breeds = Vec::new();
    for (label, forms) in BREED_TERMS {
        if forms.iter().any(|form| lowered.contains(form))
            && !breeds.iter().any(|existing| existing == label)
        {
            breeds.push((*label).to_string());
        }
    }
    if breeds.is_empty() {
        return PetFact::default();
    }
    let value = breeds.join(", ");
    PetFact::confirmed(value, forms_quote(lowered, BREED_TERMS))
}

static LITTER_WORD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:л[оа]т[а-я]{0,3}к[а-я]*|туалет[а-я]*|горш[а-я]*|лотоқ[а-я]*|лотоғ[а-я]*)")
        .expect("valid litter word regex")
});
static LITTER_NEGATIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"(?:",
        r"(?:не|ни)\s+(?:приуч|прируч|обуч|зна(?:ет|ют|ю|ешь|ем)|ход(?:ит|ят|ить)|польз|привык|осво)[а-я]*[^.!?;,]{0,30}",
        r"(?:л[оа]т[а-я]{0,3}к|туалет|горшк|лотоқ|лотоғ)",
        r"|(?:л[оа]т[а-я]{0,3}к|туалет|горшк|лотоқ|лотоғ)[а-я]*\s+(?:он\s+|она\s+|они\s+)?не\s+(?:приуч|прируч|обуч|зна|ход|польз|привык|осво)",
        r"|мимо\s+(?:л[оа]т[а-я]{0,3}к|туалет|горшк)",
        r"|(?:ходит|писает|какает)[^.!?;,]{0,25}(?:где\s+попало|под\s+себя|на\s+пол)",
        r"|(?:лоток|лоточек|туалет)\s+игнорир",
        r"|лотоқ[а-я]*\s+(?:үйретілмеген|білмейді|бармайды|үйренбеген)",
        r"|(?:не\s+приучен[а-я]*|не\s+знает|не\s+ходит)\s+(?:к\s+)?(?:латку|лотку|лоточку|лотику)",
        r")"
    ))
    .expect("valid negative litter regex")
});
static LITTER_AMBIGUOUS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"(?:",
        r"(?:приуча|преуча|учим|учится|обуча|осваива|привыка)[а-я]*\s+(?:к\s+|в\s+|на\s+)?(?:л[оа]т[а-я]{0,3}к|туалет|горшк)",
        r"|учится\s+ходить\s+в\s+(?:лоток|туалет)",
        r"|приучение\s+к\s+(?:лотку|туалету)",
        r"|на\s+стадии\s+приучен",
        r"|сейчас\s+приуча|только\s+приуча|начинаем\s+приучать",
        r"|(?:лоток|лоточек|лотк)[а-я]*\s+(?:в\s+подарок|в\s+комплекте|отдам|отдаем|прилагается|идет\s+в\s+комплекте)",
        r"|с\s+(?:лотком|лоточком)\s+(?:в\s+подарок|в\s+комплекте)",
        r"|(?:иногда|не\s+всегда|не\s+до\s+конца|почти|плохо|с\s+трудом)\s+(?:ходит|ходить|писает|мимо)?\s*(?:в\s+)?(?:лоток|лоточек|мимо\s+лотка)",
        r"|иногда\s+мимо|может\s+сходить\s+мимо|почти\s+приучен|не\s+до\s+конца\s+приучен",
        r"|лотоққа\s+үйреніп\s+келе",
        r")"
    ))
    .expect("valid ambiguous litter regex")
});
static LITTER_POSITIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"(?:",
        r"(?:приучен|приручен|обучен|привык|освоил)[а-я]*\s+(?:к\s+|в\s+|на\s+)?(?:домашнему\s+|своему\s+)?(?:л[оа]т[а-я]{0,3}к|туалет|горшк)",
        r"|(?:л[оа]т[а-я]{0,3}к|туалет|горшк)[а-я]*\s+(?:он\s+|она\s+|они\s+)?(?:знает|знают|приучен|приучен[а-я]*|освоен|освоен[а-я]*|привык|пользуется)",
        r"|знает\s+(?:свой\s+|свой\s+)?(?:л[оа]т[а-я]{0,3}к|туалет|горшк)",
        r"|(?:с\s+)?(?:л[оа]т[а-я]{0,3}к|туалет|горшк)[а-я]*\s+знаком",
        r"|знаком[а-я]*\s+с\s+(?:л[оа]т[а-я]{0,3}к|туалет|горшк)",
        r"|(?:ходит|ходит|писает|какает|справляет\s+нужду)[^.!?;]{0,32}(?:л[оа]т[а-я]{0,3}к|туалет|горшк)",
        r"|(?:л[оа]т[а-я]{0,3}к|туалет|горшк)[а-я]*\s+(?:в\s+порядке|чистый|всегда\s+чистый)",
        r"|лотоққа\s+(?:үйретілген|үйренген|дағдыланған|барады|жүреді)",
        r"|лотоқ\s+(?:біледі|таза)",
        r")"
    ))
    .expect("valid positive litter regex")
});

fn paragraph_fragments(text: &str) -> Vec<(usize, usize)> {
    let mut fragments = Vec::new();
    let mut start = 0usize;
    for (index, character) in text.char_indices() {
        if matches!(character, '.' | '!' | '?' | ';' | '\n') {
            if index > start {
                fragments.push((start, index + character.len_utf8()));
            }
            start = index + character.len_utf8();
        }
    }
    if start < text.len() {
        fragments.push((start, text.len()));
    }
    fragments
}

fn extract_litter(lowered: &str) -> PetFact {
    if let Some(matched) = LITTER_NEGATIVE.find(lowered) {
        let value = snippet(lowered, matched.start(), matched.end());
        return PetFact::denied(value.clone(), Some(value));
    }
    if let Some(matched) = LITTER_AMBIGUOUS.find(lowered) {
        let value = snippet(lowered, matched.start(), matched.end());
        return PetFact::unknown_with(value.clone(), Some(value));
    }
    // A clean sentence with a litter word and a positive verb is a confirmed
    // claim only when the sentence does not contain a negation/uncertainty.
    for (start, end) in paragraph_fragments(lowered) {
        let fragment = &lowered[start..end];
        let Some(litter) = LITTER_WORD.find(fragment) else {
            continue;
        };
        if LITTER_NEGATIVE.is_match(fragment) || LITTER_AMBIGUOUS.is_match(fragment) {
            continue;
        }
        let positive = LITTER_POSITIVE.is_match(fragment);
        let named_positive = fragment.contains("приуч")
            || fragment.contains("преуч")
            || fragment.contains("прируч")
            || fragment.contains("обучен")
            || fragment.contains("знает")
            || fragment.contains("знают")
            || fragment.contains("знаком")
            || fragment.contains("пользу")
            || fragment.contains("привык")
            || fragment.contains("осво")
            || fragment.contains("ходит")
            || fragment.contains("ходят")
            || fragment.contains("писает")
            || fragment.contains("какает")
            || fragment.contains("справля");
        if positive || named_positive {
            let matched = LITTER_POSITIVE.find(fragment).unwrap_or(litter);
            let quote = snippet(lowered, start + matched.start(), start + matched.end());
            return PetFact::confirmed(quote.clone(), Some(quote));
        }
    }
    PetFact::default()
}

fn extract_boolean_from_patterns(
    lowered: &str,
    negative: &Regex,
    positive: &Regex,
    positive_value: &str,
    negative_value: &str,
) -> PetFact {
    if let Some(matched) = negative.find(lowered) {
        let quote = snippet(lowered, matched.start(), matched.end());
        return PetFact::denied(negative_value, Some(quote));
    }
    if let Some(matched) = positive.find(lowered) {
        let quote = snippet(lowered, matched.start(), matched.end());
        return PetFact::confirmed(positive_value, Some(quote));
    }
    PetFact::default()
}

static NEUTER_NEGATIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:не\s+(?:стерилизован|кастрирован)[а-я]*|без\s+(?:стерилизации|кастрации)|(?:стерилизация|кастрация)\s+не\s+делана|(?:стерилизацию|кастрацию)\s+не\s+делали)")
        .expect("valid neuter negative regex")
});
static NEUTER_POSITIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:стерилизован[а-я]*|кастрирован[а-я]*|стерилизаци[а-я]*\s+(?:сделана|есть|проведена)|кастраци[а-я]*\s+(?:сделана|есть|проведена)|операция\s+сделана|стерилизовали|кастрировали)")
        .expect("valid neuter positive regex")
});
static VACCINE_NEGATIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:не\s+привит[а-я]*|не\s+вакцинирован[а-я]*|без\s+прививок|прививок\s+нет|нет\s+прививок|прививки\s+не\s+делал[а-я]*|не\s+прививал[а-я]*|вакцинации\s+нет|вакцинация\s+не\s+проводилась)")
        .expect("valid vaccine negative regex")
});
static VACCINE_POSITIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:привит[а-я]*|вакцинирован[а-я]*|вакцинаци[а-я]*\s+(?:есть|сделана|проведена|по\s+возрасту)|прививк[а-я]*\s+(?:есть|сделаны|по\s+возрасту|комплексные)|комплексн[а-я]*\s+прививк[а-я]*|прививки\s+есть|привита\s+по\s+возрасту|вакциналанған)")
        .expect("valid vaccine positive regex")
});
static PARASITE_NEGATIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:не\s+обработан[а-я]*\s+от|не\s+обработан[а-я]*|без\s+обработки\s+от|без\s+обработки|не\s+проглистогонен[а-я]*|не\s+проглистогонен|от\s+паразитов\s+не\s+обработан[а-я]*|есть\s+блохи|есть\s+клещи|есть\s+глисты|блохаст[а-я]*|заражен[а-я]*\s+(?:блохами|клещами|глистами))")
        .expect("valid parasite negative regex")
});
static PARASITE_POSITIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:обработан[а-я]*\s+от\s+(?:паразитов|блох|клещей|глистов|блох\s+и\s+клещей)|обработк[а-я]*\s+от\s+(?:паразитов|блох|клещей|глистов)|проглистогонен[а-я]*|дегельминтизаци[а-я]*|чист[а-я]*\s+от\s+паразитов|от\s+паразитов\s+обработан[а-я]*|обработан[а-я]*\s+от\s+паразитов|обработан[а-я]*\s+от\s+блох\s+и\s+клещей|обработаны\s+от\s+паразитов|обработан[а-я]*\s+от\s+блох|обработан[а-я]*\s+от\s+клещей|обработан[а-я]*\s+от\s+глистов)")
        .expect("valid parasite positive regex")
});
static PASSPORT_NEGATIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:без\s+(?:вет\s*)?паспорт[а-я]*|нет\s+(?:вет\s*)?паспорт[а-я]*|паспорт[а-я]*\s+нет|без\s+документов|документов\s+нет|документы\s+отдельно|паспорт\s+отдельно|без\s+ветпаспорта)")
        .expect("valid passport negative regex")
});
static PASSPORT_POSITIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:вет\s*паспорт[а-я]*|ветеринарн[а-я]*\s+паспорт[а-я]*|паспорт\s+(?:есть|на\s+руках)|с\s+(?:вет\s*)?паспортом|с\s+пакетом\s+документов|пакет\s+документов|с\s+документами|документы\s+есть|ветпаспорт\s+есть|паспорт\s+есть)")
        .expect("valid passport positive regex")
});
static SCRATCH_NEGATIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:не\s+приучен[а-я]*\s+к\s+когтеточк[а-я]*|не\s+пользуется\s+когтеточк[а-я]*|дерет\s+мебель|дерет\s+диван|портит\s+мебель|царапает\s+мебель|без\s+когтеточки)")
        .expect("valid scratch negative regex")
});
static SCRATCH_POSITIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:приучен[а-я]*\s+к\s+когтеточк[а-я]*|пользуется\s+когтеточк[а-я]*|когтеточк[а-я]*\s+(?:есть|в\s+подарок|в\s+комплекте)|с\s+когтеточк[а-я]*|точит\s+когти\s+о\s+когтеточк[а-я]*|не\s+дерет\s+мебель)")
        .expect("valid scratch positive regex")
});

const TEMPERAMENT_TERMS: &[&str] = &[
    "ласков",
    "нежн",
    "игрив",
    "активн",
    "спокойн",
    "добр",
    "дружелюб",
    "общительн",
    "контактн",
    "ручн",
    "ладит",
    "дружит",
    "любит детей",
    "любит людей",
    "любит внимание",
    "привязчив",
    "предан",
    "сообразительн",
    "умн",
    "самостоятельн",
    "независим",
    "чистоплотн",
    "аккуратн",
    "мурлыч",
    "тих",
    "молчалив",
    "болтлив",
    "характер",
    "темперамент",
    "стеснительн",
    "пуглив",
    "боязлив",
    "осторожн",
    "недоверчив",
    "агрессивн",
    "кусает",
    "царапает",
    "шипит",
    "дик",
    "нелюдим",
    "вредн",
    "ревнив",
    "навязчив",
    "энергичн",
    "подвижн",
    "шаловлив",
    "любопытн",
    "смел",
    "храбр",
    "труслив",
    "добродушн",
];

fn extract_temperament(lowered: &str) -> PetFact {
    let mut found = Vec::new();
    let mut quote = None;
    for term in TEMPERAMENT_TERMS {
        if let Some(index) = lowered.find(term) {
            let label = (*term).to_string();
            if !found.iter().any(|existing| existing == &label) {
                found.push(label);
            }
            if quote.is_none() {
                quote = Some(snippet(lowered, index, index + term.len()));
            }
            if found.len() >= 6 {
                break;
            }
        }
    }
    if found.is_empty() {
        PetFact::default()
    } else {
        PetFact::confirmed(found.join(", "), quote)
    }
}

static HEALTH_OK_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:(?:полностью\s+)?здоров[а-я]*|без\s+(?:проблем\s+со\s+здоровьем|болезней|хронических\s+заболеваний)|анализы\s+(?:чистые|хорошие|в\s+норме)|осмотрен[а-я]*\s+ветеринаром|чист[а-я]*\s+от\s+(?:блох|паразитов|болезней)|никаких\s+проблем\s+со\s+здоровьем)")
        .expect("valid health ok regex")
});
static HEALTH_ISSUE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:болен|больна|болеет|нездоров[а-я]*|хроническ[а-я]*|инвалид[а-я]*|слеп[а-я]*|глух[а-я]*|эпилепс[а-я]*|диабет[а-я]*|астм[а-я]*|аллерг[а-я]*|проблемы\s+с\s+(?:почк|сердц|печен|зуб|глаз|ушами)|больные\s+зубы|хпн|лейкоз|вич|травм[а-я]*|перелом[а-я]*|хром[а-я]*|трехлап[а-я]*|без\s+лап[а-я]*|особенн[а-я]*|течет\s+глаз|сопли|кашель|лишай|микоплазм|дерматит|незряч[а-я]*|глухот[а-я]*|слаб[а-я]*\s+зрение|плохо\s+видит|плохо\s+слышит)")
        .expect("valid health issue regex")
});

fn extract_health(lowered: &str) -> PetFact {
    let ok = HEALTH_OK_RE.find(lowered);
    let issue = HEALTH_ISSUE_RE.find(lowered);
    match (ok, issue) {
        (Some(ok), None) => {
            let quote = snippet(lowered, ok.start(), ok.end());
            PetFact::confirmed("здоров", Some(quote))
        }
        (None, Some(issue)) => {
            let quote = snippet(lowered, issue.start(), issue.end());
            PetFact::confirmed(format!("есть особенности: {}", issue.as_str()), Some(quote))
        }
        (Some(ok), Some(issue)) => {
            let quote = snippet(lowered, ok.start(), issue.end());
            PetFact::confirmed(
                format!("здоров, но есть особенности: {}", issue.as_str()),
                Some(quote),
            )
        }
        (None, None) => PetFact::default(),
    }
}

fn extract_food_care(lowered: &str) -> PetFact {
    const TERMS: &[&str] = &[
        "кушает",
        "кушать",
        "ест ",
        "питани",
        "корм",
        "сушк",
        "влажн",
        "натуралк",
        "рацион",
        "неприхотлив",
        "уход",
        "расчес",
        "вычес",
        "купа",
        "мыть",
        "чистоплотн",
        "аккуратн",
    ];
    let mut selected = Vec::new();
    for (start, end) in paragraph_fragments(lowered) {
        let fragment = lowered[start..end].trim();
        if fragment.is_empty() {
            continue;
        }
        if TERMS.iter().any(|term| fragment.contains(term)) {
            let text: String = fragment.chars().take(180).collect();
            if !selected.contains(&text) {
                selected.push(text);
            }
        }
        if selected.len() >= 2 {
            break;
        }
    }
    if selected.is_empty() {
        PetFact::default()
    } else {
        let value = selected.join("; ");
        let quote = sentence_quote(lowered, &selected[0]).or_else(|| Some(selected[0].clone()));
        PetFact::confirmed(value, quote)
    }
}

fn extract_reason(lowered: &str) -> PetFact {
    const TERMS: &[&str] = &[
        "причин",
        "отдаю потому",
        "отдаем потому",
        "потому что",
        "переезд",
        "переезжа",
        "аллерги",
        "родились",
        "родила",
        "не ужива",
        "не поладил",
        "нет времени",
        "не можем больше",
        "не имеем возможности",
        "вынужден",
        "к сожалению",
        "семейным обстоятельств",
        "смена работы",
        "уезжаю",
        "уезжаем",
        "беременн",
        "развод",
        "подобрал",
        "нашли",
        "нашел",
        "спасли",
        "спасен",
        "выброшен",
        "прибил",
        "прибилась",
        "подкинул",
        "отказник",
        "отказн",
        "не получается оставить",
        "не могу оставить",
        "невозможно оставить",
    ];
    for (start, end) in paragraph_fragments(lowered) {
        let fragment = lowered[start..end].trim();
        if TERMS.iter().any(|term| fragment.contains(term)) {
            let value: String = fragment.chars().take(180).collect();
            return PetFact::confirmed(value.clone(), Some(value));
        }
    }
    PetFact::default()
}

fn extract_multiple_pets(lowered: &str) -> PetFact {
    static SINGLE_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?:один|одна|одного|единственн[а-я]*)\s+(?:котенок|кошка|кот|котик|малыш)")
            .expect("valid single regex")
    });
    static MULTI_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?:котят[а-я]*|пом[её]т|помет|выводок|мама\s+(?:кошк[а-я]*|кошка)|кошка\s+с\s+котятами|кот\s+и\s+кошк[а-я]*|кошка\s+и\s+кот|несколько\s+(?:кош[а-я]*|кот[а-я]*|котят[а-я]*)|(?:два|две|три|четыре|пять|шесть|семь|восемь|девять|десять|\d{1,2})\s+(?:[а-я]+\s+){0,2}(?:котенк[а-я]*|котят[а-я]*|кот[а-я]*|кош[а-я]*|кошечк[а-я]*|кис[а-я]*))")
            .expect("valid multi regex")
    });
    if let Some(matched) = MULTI_RE.find(lowered) {
        let quote = snippet(lowered, matched.start(), matched.end());
        return PetFact::confirmed(matched.as_str().to_string(), Some(quote));
    }
    if let Some(matched) = SINGLE_RE.find(lowered) {
        let quote = snippet(lowered, matched.start(), matched.end());
        return PetFact::denied("один питомец", Some(quote));
    }
    PetFact::default()
}

static DISTRICT_NAMES: &[&str] = &[
    "алмалинск",
    "ауэзовск",
    "бостандыкск",
    "жетысуск",
    "медеуск",
    "наурызбайск",
    "турксибск",
    "алатауск",
];
static MICRODISTRICTS: &[&str] = &[
    "орбита",
    "самал",
    "жулдыз",
    "аксай",
    "казахфильм",
    "коктем",
    "тастак",
    "айнабулак",
    "кулагер",
    "ожет",
    "шугыла",
    "алгабас",
    "калкаман",
    "таусамалы",
    "рахат",
    "мамыр",
    "алмагуль",
    "ерменсай",
    "горный гигант",
    "керемет",
    "нурлытау",
    "думан",
    "коктобе",
    "пирогово",
];

fn extract_district(lowered: &str, listing_district: Option<&str>) -> PetFact {
    if let Some(district) = listing_district
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return PetFact::confirmed(district, Some(district.to_string()));
    }
    for stem in DISTRICT_NAMES {
        if let Some(index) = lowered.find(stem) {
            let end = lowered[index..]
                .find(|character: char| !character.is_alphanumeric() && character != '-')
                .map(|offset| index + offset)
                .unwrap_or(lowered.len());
            let mut value = snippet(lowered, index, end);
            if let Some(rest) = lowered[end..].strip_prefix(' ')
                && rest.starts_with("район")
            {
                value = format!("{value} район");
            }
            return PetFact::confirmed(value, Some(snippet(lowered, index, end)));
        }
    }
    for micro in MICRODISTRICTS {
        if let Some(index) = lowered.find(micro) {
            let value = (*micro).to_string();
            return PetFact::confirmed(
                value.clone(),
                Some(snippet(lowered, index, index + micro.len())),
            );
        }
    }
    PetFact::default()
}

static DELIVERY_NEGATIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:без\s+доставк[а-я]*|доставк[а-я]*\s+нет|не\s+доставля[а-я]*|только\s+самовывоз|самовывоз\s+только|доставка\s+не\s+осуществляется)")
        .expect("valid delivery negative regex")
});
static DELIVERY_POSITIVE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:доставк[а-я]*|доставлю|доставим|привезу|привезем|отвезу|отвезем|курьер[а-я]*|такси|отправлю|отправим|перешлю|перешлем|можем\s+привезти|можем\s+доставить|привезти)")
        .expect("valid delivery positive regex")
});
static HANDOVER_TERMS: &[&str] = &[
    "самовывоз",
    "самозабор",
    "забрать",
    "заберете",
    "заберет",
    "подъехать",
    "подъеду",
    "приехать",
    "встрет",
    "встреч",
    "у метро",
    "возле метро",
    "рядом с метро",
    "передам",
    "лично",
    "забирать с",
    "находится в",
    "живет в",
    "живем в",
    "привезем",
    "привезу",
    "отвезу",
    "отвезем",
    "доставлю",
    "доставка",
    "перевозка",
    "переноска",
    "курьер",
];

fn extract_handover(lowered: &str) -> PetFact {
    for (start, end) in paragraph_fragments(lowered) {
        let fragment = lowered[start..end].trim();
        if fragment.is_empty() {
            continue;
        }
        if HANDOVER_TERMS.iter().any(|term| fragment.contains(term)) {
            let value: String = fragment.chars().take(180).collect();
            return PetFact::confirmed(value.clone(), Some(value));
        }
    }
    PetFact::default()
}

fn collect_quotes_and_missing(profile: &mut PetProfile) {
    let mut quotes = Vec::new();
    let mut missing = Vec::new();
    let mut add = |field: &str, fact: &PetFact| {
        if let Some(quote) = &fact.quote
            && fact.state != FactState::Unknown
        {
            quotes.push(PetQuote {
                field: field.to_string(),
                quote: quote.clone(),
            });
        }
        if fact.state == FactState::Unknown {
            missing.push(field.to_string());
        }
    };
    add("species", &profile.species);
    add("name", &profile.name);
    add("sex", &profile.sex);
    add("age", &profile.age);
    add("color", &profile.color);
    add("breed", &profile.breed);
    add("litter_trained", &profile.litter_trained);
    add("scratching_post", &profile.scratching_post);
    add("neutered", &profile.neutered);
    add("vaccinated", &profile.vaccinated);
    add("parasites_treated", &profile.parasites_treated);
    add("passport", &profile.passport);
    add("temperament", &profile.temperament);
    add("health", &profile.health);
    add("food_care", &profile.food_care);
    add("reason", &profile.reason);
    add("multiple_pets", &profile.multiple_pets);
    add("district", &profile.district);
    add("handover", &profile.handover);
    add("delivery", &profile.delivery);
    profile.quotes = quotes;
    profile.missing_info = missing;
}

/// Extracts the structured profile from one listing. The source quotes are
/// always real substrings of the title/description, never generated text.
pub fn extract_profile(listing: &Listing) -> PetProfile {
    let raw = format!("{}\n{}", listing.title, listing.description);
    let attributes_text = listing
        .attributes
        .values()
        .filter_map(|value| match value {
            serde_json::Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    let cleaned = clean_text(&raw);
    let lowered = lower_normalized(&format!("{raw}\n{attributes_text}"));
    let title_lower = lower_normalized(&listing.title);
    let (age, age_months) = extract_age(&lowered);
    let species = extract_species(&title_lower, &lowered, listing.category_id);
    let litter_trained = if species.value.as_deref() == Some("cat") {
        extract_litter(&lowered)
    } else {
        PetFact::default()
    };
    let mut profile = PetProfile {
        species,
        name: extract_name(&cleaned),
        sex: extract_sex(&lowered),
        age,
        age_months,
        color: extract_color(&lowered),
        breed: extract_breed(&lowered),
        litter_trained,
        scratching_post: extract_boolean_from_patterns(
            &lowered,
            &SCRATCH_NEGATIVE,
            &SCRATCH_POSITIVE,
            "приучен к когтеточке",
            "не приучен к когтеточке",
        ),
        neutered: extract_boolean_from_patterns(
            &lowered,
            &NEUTER_NEGATIVE,
            &NEUTER_POSITIVE,
            "стерилизован/кастрирован",
            "не стерилизован",
        ),
        vaccinated: extract_boolean_from_patterns(
            &lowered,
            &VACCINE_NEGATIVE,
            &VACCINE_POSITIVE,
            "привит",
            "не привит",
        ),
        parasites_treated: extract_boolean_from_patterns(
            &lowered,
            &PARASITE_NEGATIVE,
            &PARASITE_POSITIVE,
            "обработан от паразитов",
            "не обработан от паразитов",
        ),
        passport: extract_boolean_from_patterns(
            &lowered,
            &PASSPORT_NEGATIVE,
            &PASSPORT_POSITIVE,
            "есть ветпаспорт",
            "нет ветпаспорта",
        ),
        temperament: extract_temperament(&lowered),
        health: extract_health(&lowered),
        food_care: extract_food_care(&lowered),
        reason: extract_reason(&lowered),
        multiple_pets: extract_multiple_pets(&lowered),
        district: extract_district(&lowered, listing.district.as_deref()),
        handover: extract_handover(&lowered),
        delivery: extract_boolean_from_patterns(
            &lowered,
            &DELIVERY_NEGATIVE,
            &DELIVERY_POSITIVE,
            "доставка",
            "без доставки",
        ),
        ..Default::default()
    };
    collect_quotes_and_missing(&mut profile);
    profile
}

static PAID_OR_EXCHANGE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"(?:",
        r"прода(?:м|ю|ет|ется|ются|жа|вать|жи|дим|ем)",
        r"|покупа(?:ю|ем|ть)",
        r"|куплю|купим",
        r"|цена|цены|цене|цену|ценой",
        r"|торг\b|торг\s|договорн",
        r"|за\s+\d{3,}(?:\s*(?:тг|тенге|₸|руб|р\.|долл|\$|€))?",
        r"|за\s+\d{1,3}(?:[\s\d]{0,6})\s*(?:тг|тенге|₸|руб|р\.|долл|\$|€)",
        r"|за\s+(?:корм|еду|пачку|мешок|помощь\s+(?:кормом|деньгами)|символическ)",
        r"|на\s+корм",
        r"|символическая\s+плата|за\s+символическую\s+плату|небольшая\s+плата",
        r"|возмещ|компенсац|в\s+счет|в\s+счёт|(?:^|[^а-я])платно(?:$|[^а-я])|не\s+бесплатно|за\s+деньги",
        r"|депозит|залог|предоплат|аванс|бронь|бронирован|забронир",
        r"|рассрочк|кредит|в\s+рассрочку",
        r"|обмен|обменяю|меняю|бартер",
        r"|аренд|прокат|в\s+аренду|напрокат",
        r"|взнос|доплат",
        r")"
    ))
    .expect("valid paid regex")
});

fn regex_matches_unnegated(text: &str, regex: &Regex) -> Option<String> {
    for matched in regex.find_iter(text) {
        let start = matched.start();
        let end = matched.end();
        let prefix_start = text[..start]
            .char_indices()
            .rev()
            .nth(22)
            .map(|(index, _)| index)
            .unwrap_or(0);
        let prefix = &text[prefix_start..start];
        let suffix_end = text[end..]
            .char_indices()
            .nth(18)
            .map(|(offset, _)| end + offset)
            .unwrap_or(text.len());
        let suffix = &text[end..suffix_end];
        let negated = ["не ", "без ", "нет ", "не имеет "]
            .iter()
            .any(|marker| prefix.contains(marker))
            || [" не ", " нет", " отсутств"]
                .iter()
                .any(|marker| suffix.contains(marker));
        if !negated {
            return Some(snippet(text, start, end));
        }
    }
    None
}

fn paid_exclusion(lowered: &str) -> Option<String> {
    if let Some(found) = regex_matches_unnegated(lowered, &PAID_OR_EXCHANGE_RE) {
        return Some(found);
    }
    None
}

static FREE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:бесплатн[а-я]*|безвозмездн[а-я]*|бесплато|безплатн[а-я]*|даром|в\s+дар|за\s+спасибо|без\s+платы|тегін|тегин)")
        .expect("valid free regex")
});
static ADOPTION_POSITIVE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?:отдам|отдаю|отдаем|отдадим|отдается|отдаются|отдавай)[а-я]*|раздам|раздаю|раздаем|раздача|пристро(?:ю|им|ить)|пристраива[а-я]*|пристройство|ищет\s+(?:дом|семью|хозяина|хозяев|новый\s+дом|свою\s+семью|любящую\s+семью|самый\s+добрый\s+дом|свой\s+дом)|ищем\s+(?:дом|семью|хозяев)|ищут\s+(?:дом|семью|хозяев)|нужен\s+(?:дом|хозяин)|нужна\s+семья|нужны\s+(?:руки|хозяева)|заберите|забирайте|в\s+(?:добрые|хорошие|заботливые|ответственные|любящие|надежные)\s+руки|в\s+(?:любящую|добрую|новую)\s+семью|в\s+дар|дарим|подарю|даром|бесплатно|безвозмездно|за\s+спасибо|adopt|rehome|free\s+to\s+good\s+home|тегін|баспана|үйге\s+қарай",
    )
    .expect("valid adoption regex")
});
static WANTED_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"(?:",
        r"куплю|купим|покупаю|покупаем",
        r"|приму\s+в\s+дар|примем\s+в\s+дар|возьму\s+в\s+дар|возьмем\s+в\s+дар",
        r"|ищу\s+(?:кошк[а-я]*|кот[а-я]*|котенк[а-я]*|котят[а-я]*|кис[а-я]*|мысык[а-я]*)",
        r"|ищем\s+(?:кошк[а-я]*|кот[а-я]*|котенк[а-я]*|котят[а-я]*|кис[а-я]*|мысык[а-я]*)",
        r"|нужен\s+(?:котенок|кот|котик|кошка|кошечка|котят[а-я]*)|нужна\s+(?:кошка|кошечка|котенок)",
        r"|хочу\s+(?:кошку|кота|котенка)|возьму\s+(?:кошку|кота|котенка)",
        r"|возьму\s+на\s+передержку|возьмем\s+на\s+передержку",
        r"|ищу\s+потеряшк[а-я]*|ищем\s+потеряшк[а-я]*",
        r")"
    ))
    .expect("valid wanted regex")
});
static LOST_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:потерял(?:ся|ась|и)?|пропал(?:а|и)?|потеряшк[а-я]*|пропал\s+кот|потерялся\s+кот|потерялась\s+кошка|пропала\s+кошка)")
        .expect("valid lost regex")
});
static BREEDING_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:для\s+разведен|в\s+разведен|племенн[а-я]*|племя|для\s+вязки|вязк[а-я]*|производител[а-я]*|питомник[а-я]*|заводчик[а-я]*|выставочн[а-я]*|шоу\s+класс|бридинг|разведен[а-я]*\s+котят)")
        .expect("valid breeding regex")
});
static BOARDING_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:зоогостиниц[а-я]*|гостиниц[а-я]*\s+для\s+животн[а-я]*|услуг[а-я]*\s+передержк[а-я]*|предлага[а-я]*\s+передержк[а-я]*|возьму\s+на\s+передержку|возьмем\s+на\s+передержку|передержка\s+кошек|присмотр\s+за\s+(?:кошк[а-я]*|животн[а-я]*)|dog\s*sitter|на\s+время\s+отпуска|гостиница\s+для\s+кошек)")
        .expect("valid boarding regex")
});
static PET_GOODS_TITLE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:лоток|логочек|корм|наполнитель|когтеточк|переноск|домик|лежанк|кормушк|поилк|ошейник|шлейк|одежд|пеленк|средство|шампун|витамин|добавк|лекарств|туалет\s+для|столбик|царапк|игрушк|чехол|аксессуар|расческ|щетк|подстилк|летник|выгул|вольер|комплекс)")
        .expect("valid pet goods regex")
});
static PET_GOODS_TITLE_START_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:(?:отдам|отдаю|отдаем|продам|продаю|подарю|раздам|даром|бесплатно)\s+)?(?:лоток|логочек|корм|наполнитель|когтеточк|переноск|домик|лежанк|кормушк|поилк|ошейник|шлейк|одежд|пеленк|средство|шампун|витамин|добавк|лекарств|туалет\s+для|столбик|царапк|игрушк|чехол|аксессуар|расческ|щетк|подстилк|летник|выгул|вольер|комплекс)")
        .expect("valid pet goods start regex")
});
static LIVE_CAT_TITLE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:^|[^а-я])(?:котенок|котят[а-я]*|кошк[а-я]*|кошечк[а-я]*|кот|кота|коту|котом|котик[а-я]*|кис[а-я]*|кот[а-я]*)(?:$|[^а-я])")
        .expect("valid live cat title regex")
});
static FOR_COMPAT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:для\s+(?:кош[а-я]*|кот[а-я]*|котят[а-я]*|животных|питомцев))")
        .expect("valid compatibility regex")
});
static NON_PET_ITEM_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:полукомбинезон|комбинезон|куртк|курька|reima|наушник|одежд|футболк|платье|обув|кроссовк|тикток|тик-ток|зооо|монетизаци|аккаунт|накрутк|раскрутк|продвижен|заработок|крипт|инвестиц|лампа|рептили|телефон|ноутбук|велосипед|самокат|кресло|диван|шкаф|стол|стул)")
        .expect("valid non-pet regex")
});

fn is_pet_goods_listing(listing: &Listing, _lowered: &str) -> bool {
    let title = lower_normalized(&listing.title);
    if title_species_is_absent(&title) && NON_PET_ITEM_RE.is_match(&title) {
        return true;
    }
    if PET_GOODS_TITLE_START_RE.is_match(&title) {
        return true;
    }
    if FOR_COMPAT_RE.is_match(&title) && PET_GOODS_TITLE_RE.is_match(&title) {
        let without_compat = FOR_COMPAT_RE.replace_all(&title, " ");
        if !LIVE_CAT_TITLE_RE.is_match(&without_compat) {
            return true;
        }
    }
    false
}

fn title_species_is_absent(title_lower: &str) -> bool {
    !CAT_RE.is_match(title_lower)
        && !DOG_RE.is_match(title_lower)
        && !OTHER_SPECIES_RE.is_match(title_lower)
}

const OTHER_CITIES: &[&str] = &[
    "астан",
    "шымкент",
    "актобе",
    "тараз",
    "павлодар",
    "усть-каменогорск",
    "семей",
    "атырау",
    "костанай",
    "кызылорд",
    "актау",
    "уральск",
    "петропавловск",
    "туркестан",
    "темиртау",
    "экибастуз",
    "рудный",
    "жезказган",
    "балхаш",
    "кокшетау",
    "талдыкорган",
];
const SUBURBS: &[&str] = &[
    "каскелен",
    "талгар",
    "есик",
    "иссык",
    "конаев",
    "капшагай",
    "боралдай",
    "узынагаш",
    "шелек",
    "чилик",
    "жаркент",
    "хоргос",
    "алматинская область",
    "алматинской области",
    "алматинскую область",
    "алматинской обл",
    "райымбек",
    "кеген",
    "нарынкол",
    "ескельды",
    "сарыозек",
    "баканас",
    "бахбахты",
    "ават",
    "жаланаш",
    "тургень",
    "турген",
    "таутургень",
    "кыргауылды",
    "енибек",
    "шиликтобе",
    "бесагаш",
    "кызылкайрат",
    "алмалыбак",
    "ыссык",
    "шыгыс",
];

fn is_wanted(lowered: &str) -> bool {
    for matched in WANTED_RE.find_iter(lowered) {
        let text = matched.as_str();
        let start = matched.start();
        let end = matched.end();
        if (text.starts_with("ищу") || text.starts_with("ищем")) && {
            let after = &lowered[end..lowered.len().min(end + 60)];
            after.contains("семью")
                || after.contains("дом")
                || after.contains("хозя")
                || after.contains("руки")
        } {
            // "ищем котенку любящую семью" / "ищу кошке дом" is giving a
            // pet, not asking for one.
            continue;
        }
        let prefix_start = lowered[..start]
            .char_indices()
            .rev()
            .nth(14)
            .map(|(index, _)| index)
            .unwrap_or(0);
        if lowered[prefix_start..start].contains("не ") {
            continue;
        }
        return true;
    }
    false
}

fn found_lost_context(lowered: &str, start: usize) -> bool {
    let prefix_start = lowered[..start]
        .char_indices()
        .rev()
        .nth(34)
        .map(|(index, _)| index)
        .unwrap_or(0);
    let prefix = &lowered[prefix_start..start];
    [
        "наверное",
        "возможно",
        "видимо",
        "нашли",
        "найден",
        "найдена",
        "подобрали",
        "похоже",
    ]
    .iter()
    .any(|marker| prefix.contains(marker))
}

const WORD_SUFFIXES: &[&str] = &[
    "ами", "ах", "ам", "ом", "ем", "ой", "ей", "ов", "а", "е", "у", "ы", "и",
];

fn contains_word_marker(text: &str, marker: &str) -> bool {
    marker_position(text, marker).is_some()
}

fn marker_position(text: &str, marker: &str) -> Option<usize> {
    if marker.contains(' ') {
        return text.find(marker);
    }
    let mut offset = 0usize;
    while let Some(found) = text[offset..].find(marker) {
        let start = offset + found;
        let end = start + marker.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .is_none_or(|character| !character.is_alphabetic());
        if before_ok {
            let after = &text[end..];
            let after_ok = after
                .chars()
                .next()
                .is_none_or(|character| !character.is_alphabetic())
                || WORD_SUFFIXES.iter().any(|suffix| {
                    after.strip_prefix(suffix).is_some_and(|rest| {
                        rest.chars()
                            .next()
                            .is_none_or(|character| !character.is_alphabetic())
                    })
                });
            if after_ok {
                return Some(start);
            }
        }
        offset = end;
    }
    None
}

fn city_exclusion(
    listing: &Listing,
    filters: &PetFilters,
    lowered: &str,
) -> (Option<String>, bool) {
    let requested = filters.city.trim().to_lowercase().replace('ё', "е");
    let listing_city = listing
        .city
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase()
        .replace('ё', "е");
    let text_has_almaty = lowered.contains("алматы")
        || lowered.contains("алмалинск")
        || lowered.contains("бостандыкск")
        || lowered.contains("ауэзовск")
        || lowered.contains("жетысуск")
        || lowered.contains("медеуск")
        || lowered.contains("наурызбайск")
        || lowered.contains("турксибск")
        || lowered.contains("алатауск")
        || listing.district.is_some();
    let shipping_context = |position: usize| {
        let prefix_start = lowered[..position]
            .char_indices()
            .rev()
            .nth(26)
            .map(|(index, _)| index)
            .unwrap_or(0);
        let prefix = &lowered[prefix_start..position];
        [
            "доставка в",
            "доставлю в",
            "отправлю в",
            "отвезу в",
            "привезу в",
            "переезжаю в",
        ]
        .iter()
        .any(|marker| prefix.contains(marker))
    };
    let mentions_other_city = OTHER_CITIES.iter().find_map(|city| {
        marker_position(lowered, city)
            .filter(|position| !shipping_context(*position))
            .map(|_| *city)
    });
    let mentions_suburb = SUBURBS.iter().find_map(|suburb| {
        marker_position(lowered, suburb)
            .filter(|position| !shipping_context(*position))
            .map(|_| *suburb)
    });
    if requested == "алматы" {
        let city_is_almaty =
            listing_city.is_empty() || listing_city == "алматы" || listing_city.contains("алматы");
        let city_is_suburb = SUBURBS
            .iter()
            .any(|suburb| contains_word_marker(&listing_city, suburb))
            || listing_city.contains("алматинская область");
        let city_is_other = !listing_city.is_empty()
            && !city_is_almaty
            && OTHER_CITIES
                .iter()
                .any(|city| contains_word_marker(&listing_city, city));
        if city_is_other || (!listing_city.is_empty() && !city_is_almaty && !city_is_suburb) {
            return (Some("other_city".into()), false);
        }
        if (city_is_suburb || mentions_suburb.is_some()) && !filters.include_suburbs {
            return (Some("suburb".into()), true);
        }
        if mentions_other_city.is_some() {
            return (Some("other_city".into()), false);
        }
        if city_is_suburb && filters.include_suburbs {
            return (None, true);
        }
        if listing_city == "алматы" || text_has_almaty {
            return (None, false);
        }
        return (Some("unknown_city".into()), false);
    }
    if listing_city == requested || lowered.contains(&requested) {
        (None, false)
    } else {
        (Some("other_city".into()), false)
    }
}

/// Pure classification of one listing against the search filters.
pub fn analyze_listing(listing: &Listing, filters: &PetFilters) -> (PetProfile, PetClassification) {
    let profile = extract_profile(listing);
    let raw = format!("{}\n{}", listing.title, listing.description);
    let lowered = lower_normalized(&raw);
    let mut reasons: Vec<String> = Vec::new();
    let cat = profile
        .species
        .value
        .as_deref()
        .is_some_and(|value| value == "cat")
        && profile.species.state == FactState::Confirmed;
    if filters.species == "cat" && !cat {
        reasons.push("non_cat".into());
    }

    // Paid/exchange/deposit/symbolic compensation. Price type and positive
    // numeric price are authoritative, text markers catch "free" category
    // ads that still ask for food or money.
    let price_not_free = matches!(listing.price_type, PriceType::Exchange)
        || matches!(listing.price_type, PriceType::Fixed | PriceType::Negotiable)
            && listing.price_kzt.unwrap_or(0) > 0
        || listing.price_kzt.unwrap_or(0) > 0;
    let paid_text = paid_exclusion(&lowered);
    if price_not_free || paid_text.is_some() {
        let reason = if let Some(found) = &paid_text {
            let lowered_found = found.to_lowercase();
            if lowered_found.contains("обмен") {
                "exchange"
            } else if lowered_found.contains("залог")
                || lowered_found.contains("депозит")
                || lowered_found.contains("предоплат")
                || lowered_found.contains("бронь")
            {
                "deposit"
            } else if lowered_found.contains("за корм")
                || lowered_found.contains("на корм")
                || lowered_found.contains("символич")
                || lowered_found.contains("возмещ")
                || lowered_found.contains("компенсац")
                || lowered_found.contains("помощь")
            {
                "symbolic_compensation"
            } else {
                "paid"
            }
        } else {
            "paid"
        };
        reasons.push(reason.into());
    }
    let free_price = listing.price_type == PriceType::Free || listing.price_kzt == Some(0);
    let free_text = FREE_RE.is_match(&lowered);
    let handover_positive = ADOPTION_POSITIVE_RE.is_match(&lowered) || free_price || free_text;
    let price_ok =
        (free_price || free_text || (handover_positive && !price_not_free && paid_text.is_none()))
            && !price_not_free
            && paid_text.is_none();
    let free = price_ok;

    if is_wanted(&lowered) {
        reasons.push("wanted".into());
    }
    let lost = LOST_RE.find_iter(&lowered).any(|matched| {
        let start = matched.start();
        let prefix_start = lowered[..start]
            .char_indices()
            .rev()
            .nth(14)
            .map(|(index, _)| index)
            .unwrap_or(0);
        !lowered[prefix_start..start].contains("не ") && !found_lost_context(&lowered, start)
    });
    if lost {
        reasons.push("lost".into());
    }
    if BREEDING_RE.is_match(&lowered) {
        reasons.push("breeding".into());
    }
    if BOARDING_RE.is_match(&lowered) {
        reasons.push("boarding".into());
    }
    if is_pet_goods_listing(listing, &lowered) {
        reasons.push("pet_goods".into());
    }
    let (city_reason, suburb) = city_exclusion(listing, filters, &lowered);
    let city_ok = city_reason.is_none();
    if let Some(reason) = city_reason {
        reasons.push(reason);
    }

    // Litter training: explicit denial excludes, explicit confirmation makes
    // the card suitable, in-progress/gift/uncertain/unknown go to clarify.
    let litter = match profile.litter_trained.state {
        FactState::Confirmed => "trained",
        FactState::Denied => {
            if filters.require_litter_trained {
                reasons.push("not_litter_trained".into());
            }
            "not_trained"
        }
        FactState::Unknown => {
            let value = profile
                .litter_trained
                .value
                .as_deref()
                .unwrap_or_default()
                .to_lowercase();
            if value.contains("приуча")
                || value.contains("учим")
                || value.contains("учится")
                || value.contains("обуча")
                || value.contains("үйреніп")
            {
                reasons.push("litter_in_progress".into());
                "in_progress"
            } else if value.contains("подар")
                || value.contains("комплект")
                || value.contains("прилага")
            {
                reasons.push("litter_in_gift".into());
                "in_gift"
            } else if value.contains("иногда")
                || value.contains("не всегда")
                || value.contains("мимо")
                || value.contains("плохо")
                || value.contains("почти")
            {
                reasons.push("litter_ambiguous".into());
                "ambiguous"
            } else {
                reasons.push("litter_unknown".into());
                "unknown"
            }
        }
    };
    if !free
        && !reasons.iter().any(|reason| {
            matches!(
                reason.as_str(),
                "paid" | "exchange" | "deposit" | "symbolic_compensation"
            )
        })
    {
        reasons.push("not_free_adoption".into());
    }
    if !handover_positive && !reasons.iter().any(|reason| reason == "free") {
        // Price free plus a cat listing is still a free-adoption signal;
        // otherwise a cat advertised with no handover/free intent is excluded.
        if !free_price && !free_text {
            reasons.push("no_adoption_intent".into());
        }
    }
    if filters.require_neutered && profile.neutered.state != FactState::Confirmed {
        // Display-only by default; only an explicit user requirement filters.
        reasons.push("neutered_required".into());
    }
    if filters.require_vaccinated && profile.vaccinated.state != FactState::Confirmed {
        reasons.push("vaccinated_required".into());
    }
    let mut missing_preference = false;
    if let Some(wanted) = filters.normalized_sex() {
        match profile.sex.value.as_deref() {
            Some(actual @ ("male" | "female")) if actual == wanted => {}
            Some("male" | "female") => reasons.push("wrong_sex".into()),
            _ => {
                missing_preference = true;
                reasons.push("unknown_sex".into());
            }
        }
    }
    if let Some(group) = filters.normalized_age_group()
        && !age_matches(&profile, &group)
    {
        if profile.age_months.is_some() {
            reasons.push("wrong_age".into());
        } else {
            missing_preference = true;
            reasons.push("unknown_age".into());
        }
    }
    if let Some(breed) = filters.normalized_breed()
        && !lowered.contains(&breed)
        && !profile
            .breed
            .value
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
            .contains(&breed)
    {
        reasons.push("wrong_breed".into());
    }
    reasons.sort();
    reasons.dedup();
    let excluded = reasons.iter().any(|reason| {
        matches!(
            reason.as_str(),
            "non_cat"
                | "paid"
                | "exchange"
                | "deposit"
                | "symbolic_compensation"
                | "wanted"
                | "lost"
                | "breeding"
                | "boarding"
                | "pet_goods"
                | "other_city"
                | "suburb"
                | "unknown_city"
                | "not_litter_trained"
                | "wrong_age"
                | "wrong_sex"
                | "wrong_breed"
                | "not_free_adoption"
                | "no_adoption_intent"
                | "neutered_required"
                | "vaccinated_required"
        )
    });
    let decision = if excluded {
        "excluded"
    } else if !missing_preference && (litter == "trained" || !filters.require_litter_trained) {
        "suitable"
    } else {
        "clarify"
    };
    let classification = PetClassification {
        decision: decision.into(),
        reasons,
        handover_positive,
        free,
        litter: litter.into(),
        city_ok,
        suburb,
        cat,
    };
    (profile, classification)
}

/// True when the true publication date (created_time, not bump time) is
/// within the requested freshness window. Missing dates are not rejected.
pub fn is_fresh(listing: &Listing, filters: &PetFilters, now: DateTime<Utc>) -> bool {
    let Some(created) = listing.created_at.or(listing.published_at) else {
        return true;
    };
    let cutoff = now - Duration::days(i64::from(filters.max_age_days));
    created >= cutoff && created <= now + Duration::days(1)
}

pub fn age_matches(profile: &PetProfile, group: &str) -> bool {
    let months = profile.age_months;
    match group {
        "kitten" => {
            months.is_some_and(|value| value <= 12)
                || profile
                    .age
                    .value
                    .as_deref()
                    .is_some_and(|value| value.contains("котен") || value.contains("малыш"))
        }
        "adult" => {
            months.is_some_and(|value| value > 12 && value <= 96)
                || profile
                    .age
                    .value
                    .as_deref()
                    .is_some_and(|value| value.contains("взросл"))
        }
        "senior" => {
            months.is_some_and(|value| value > 96)
                || profile
                    .age
                    .value
                    .as_deref()
                    .is_some_and(|value| value.contains("пожил") || value.contains("стар"))
        }
        _ => true,
    }
}

pub fn preference_score(profile: &PetProfile, filters: &PetFilters) -> i32 {
    let mut score = 0;
    if let Some(sex) = filters.normalized_sex()
        && profile.sex.value.as_deref() == Some(sex.as_str())
    {
        score += 30;
    }
    if let Some(age) = filters.normalized_age_group()
        && age_matches(profile, &age)
    {
        score += 20;
    }
    if let Some(breed) = filters.normalized_breed()
        && profile
            .breed
            .value
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
            .contains(&breed)
    {
        score += 20;
    }
    if profile.neutered.state == FactState::Confirmed {
        score += 3;
    }
    if profile.vaccinated.state == FactState::Confirmed {
        score += 2;
    }
    if profile.parasites_treated.state == FactState::Confirmed {
        score += 1;
    }
    score
}

pub fn freshness_timestamp(listing: &Listing) -> i64 {
    listing
        .created_at
        .or(listing.published_at)
        .map(|date| date.timestamp())
        .unwrap_or(0)
}

/// Merges duplicate observations of the same OLX id from both categories.
pub fn merge_listing(existing: &mut Listing, incoming: &Listing) {
    if existing.description.len() < incoming.description.len() {
        existing.description = incoming.description.clone();
    }
    if existing.image_url.is_none() {
        existing.image_url = incoming.image_url.clone();
    }
    let mut photos: BTreeSet<String> = existing.photos.iter().cloned().collect();
    for photo in &incoming.photos {
        photos.insert(photo.clone());
    }
    existing.photos = photos.into_iter().take(6).collect();
    if existing.city.is_none() {
        existing.city = incoming.city.clone();
    }
    if existing.district.is_none() {
        existing.district = incoming.district.clone();
    }
    if existing.seller_id.is_none() {
        existing.seller_id = incoming.seller_id.clone();
    }
    if existing.created_at.is_none() {
        existing.created_at = incoming.created_at;
    }
    if existing.bumped_at.is_none()
        || incoming
            .bumped_at
            .is_some_and(|date| existing.bumped_at.is_some_and(|current| date > current))
    {
        existing.bumped_at = incoming.bumped_at.or(existing.bumped_at);
    }
    if existing.published_at.is_none() {
        existing.published_at = incoming.published_at;
    }
    if existing.price_type != PriceType::Free && incoming.price_type == PriceType::Free {
        existing.price_type = PriceType::Free;
        existing.price_kzt = Some(0);
    } else if existing.price_kzt.is_none() {
        existing.price_kzt = incoming.price_kzt;
        existing.price_type = incoming.price_type;
    }
    for (key, value) in &incoming.attributes {
        existing
            .attributes
            .entry(key.clone())
            .or_insert_with(|| value.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(title: &str, description: &str) -> Listing {
        Listing {
            url: "https://www.olx.kz/d/obyavlenie/cat-ID100.html".into(),
            title: title.into(),
            price_kzt: Some(0),
            price_type: PriceType::Free,
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            created_at: Some(Utc::now()),
            description: description.into(),
            ..Default::default()
        }
    }

    #[test]
    fn default_filters_match_personal_defaults() {
        let filters = PetFilters::default();
        assert_eq!(filters.city, "Алматы");
        assert!(!filters.include_suburbs);
        assert_eq!(filters.species, "cat");
        assert_eq!(filters.sex, None);
        assert_eq!(filters.age_group, None);
        assert_eq!(filters.breed, None);
        assert_eq!(filters.price, "free");
        assert!(filters.require_litter_trained);
        assert!(!filters.require_neutered);
        assert!(!filters.require_vaccinated);
        assert_eq!(filters.max_age_days, 7);
        assert!(!filters.notifications);
        assert!(filters.validate().is_ok());
    }

    #[test]
    fn optional_preferences_change_admission_not_just_sort_order() {
        let cat = listing("Кошечка ищет дом", "Отдам в добрые руки, девочка, 2 года");
        let mut filters = PetFilters {
            require_litter_trained: false,
            sex: Some("female".into()),
            ..PetFilters::default()
        };
        assert_eq!(analyze_listing(&cat, &filters).1.decision, "suitable");
        filters.sex = Some("male".into());
        assert!(analyze_listing(&cat, &filters).1.excluded());
        filters.sex = None;
        filters.age_group = Some("kitten".into());
        assert!(analyze_listing(&cat, &filters).1.excluded());
        filters.age_group = None;
        filters.breed = Some("сфинкс".into());
        assert!(analyze_listing(&cat, &filters).1.excluded());
    }

    #[test]
    fn confirmed_litter_is_suitable_and_missing_litter_is_clarify() {
        let (profile, classification) = analyze_listing(
            &listing(
                "Кошечка ищет дом",
                "Отдадим в добрые руки, к лотку приучена, стерилизована, 2 года",
            ),
            &PetFilters::default(),
        );
        assert_eq!(profile.litter_trained.state, FactState::Confirmed);
        assert_eq!(classification.decision, "suitable", "{classification:?}");
        assert_eq!(profile.neutered.state, FactState::Confirmed);
        assert_eq!(profile.sex.value.as_deref(), Some("female"));

        let (_, clarify) = analyze_listing(
            &listing("Котик ищет дом", "Отдам в добрые руки, ласковый, 1 год"),
            &PetFilters::default(),
        );
        assert_eq!(clarify.decision, "clarify", "{clarify:?}");
        assert!(clarify.reasons.contains(&"litter_unknown".into()));
    }

    #[test]
    fn untrained_negations_and_typos_are_classified_conservatively() {
        let (_, denied) = analyze_listing(
            &listing(
                "Котенок в добрые руки",
                "Отдам бесплатно, к лотку не приучен, ходит мимо лотка",
            ),
            &PetFilters::default(),
        );
        assert_eq!(denied.decision, "excluded");
        assert!(denied.reasons.contains(&"not_litter_trained".into()));

        let (_, typo) = analyze_listing(
            &listing(
                "Кошечка в добрые руки",
                "Отдам, к лотку приученна, знает латок, кушает сама",
            ),
            &PetFilters::default(),
        );
        assert_eq!(typo.decision, "suitable", "{typo:?}");

        let (_, in_progress) = analyze_listing(
            &listing(
                "Котенок ищет дом",
                "Отдам в добрые руки, сейчас приучаем к лотку",
            ),
            &PetFilters::default(),
        );
        assert_eq!(in_progress.decision, "clarify", "{in_progress:?}");
        assert!(in_progress.reasons.contains(&"litter_in_progress".into()));

        let (_, gift) = analyze_listing(
            &listing(
                "Кошечка в добрые руки",
                "Отдам в хорошие руки, лоток в подарок",
            ),
            &PetFilters::default(),
        );
        assert_eq!(gift.decision, "clarify", "{gift:?}");
        assert!(gift.reasons.contains(&"litter_in_gift".into()));
    }

    #[test]
    fn paid_wanted_lost_breeding_goods_and_other_cities_are_excluded() {
        for (title, description, price_type, price) in [
            (
                "Британские котята",
                "Продаются котята, к лотку приучены",
                PriceType::Fixed,
                50_000,
            ),
            (
                "Кошечка в добрые руки",
                "Отдам за корм, к лотку приучена",
                PriceType::Free,
                0,
            ),
            ("Куплю котенка", "Приму в дар котенка", PriceType::Free, 0),
            ("Пропал котик", "Потерялся кот, ищем", PriceType::Free, 0),
            (
                "Котята для разведения",
                "Питомник, к лотку приучены",
                PriceType::Free,
                0,
            ),
            (
                "Отдам корм для кошек",
                "Корм сухой, 2 кг",
                PriceType::Free,
                0,
            ),
        ] {
            let mut item = listing(title, description);
            item.price_type = price_type;
            item.price_kzt = Some(price);
            let (_, classification) = analyze_listing(&item, &PetFilters::default());
            assert_eq!(
                classification.decision, "excluded",
                "{title}: {classification:?}"
            );
        }
        let mut other = listing("Кошка ищет дом", "Отдам, к лотку приучена");
        other.city = Some("Астана".into());
        let (_, classification) = analyze_listing(&other, &PetFilters::default());
        assert_eq!(classification.decision, "excluded");
        assert!(classification.reasons.contains(&"other_city".into()));
    }

    #[test]
    fn multiple_pets_and_profile_fields_are_extracted() {
        let (profile, classification) = analyze_listing(
            &listing(
                "Кошка Мурка и котята ищут дом",
                "Отдадим в добрые руки двоих котят и маму. Кошку зовут Мурка, девочка, 3 года, рыжая, к лотку приучены, стерилизована, привита, обработана от паразитов, есть ветпаспорт, ласковая, здорова, ест сухой корм, причина - переезд. Забрать можно самовывозом из Бостандыкского района",
            ),
            &PetFilters::default(),
        );
        assert_eq!(classification.decision, "suitable", "{classification:?}");
        assert_eq!(profile.multiple_pets.state, FactState::Confirmed);
        assert_eq!(profile.name.value.as_deref(), Some("Мурка"));
        assert_eq!(profile.sex.value.as_deref(), Some("female"));
        assert_eq!(profile.age.value.as_deref(), Some("3 года"));
        assert_eq!(profile.district.state, FactState::Confirmed);
        assert!(!profile.quotes.is_empty());
        assert!(
            profile
                .quotes
                .iter()
                .any(|quote| quote.field == "litter_trained")
        );
        assert!(
            profile.missing_info.contains(&"delivery".into())
                || profile.delivery.state == FactState::Unknown
        );
    }

    #[test]
    fn kazakh_variants_negations_and_nearby_neuter_are_handled() {
        let (_, kk) = analyze_listing(
            &listing("Мысықтар үйге тегін", "Лотоққа үйретілген, тегін, Алматы"),
            &PetFilters::default(),
        );
        assert_eq!(kk.decision, "suitable", "{kk:?}");

        // "не стерилизована" must not negate an independent litter claim.
        let (_, suitable) = analyze_listing(
            &listing(
                "Кошечка в добрые руки",
                "Отдам в хорошие руки, не стерилизована, к лотку приучена, 2 года",
            ),
            &PetFilters::default(),
        );
        assert_eq!(suitable.decision, "suitable", "{suitable:?}");

        // "не приучена к корму, к лотку приучена" is not a litter denial.
        let (_, comma) = analyze_listing(
            &listing(
                "Котик в добрые руки",
                "Отдам в добрые руки, не приучен к корму, к лотку приучен",
            ),
            &PetFilters::default(),
        );
        assert_eq!(comma.decision, "suitable", "{comma:?}");
    }

    #[test]
    fn wrong_city_despite_location_and_suburbs_are_excluded() {
        let mut wrong_text = listing(
            "Отдам кошку в добрые руки",
            "К лотку приучена, находимся в Астане",
        );
        wrong_text.city = Some("Алматы".into());
        let (_, classification) = analyze_listing(&wrong_text, &PetFilters::default());
        assert_eq!(classification.decision, "excluded");
        assert!(classification.reasons.contains(&"other_city".into()));

        let mut suburb = listing("Кошечка в добрые руки", "К лотку приучена, Каскелен");
        suburb.city = Some("Алматы".into());
        let (_, classification) = analyze_listing(&suburb, &PetFilters::default());
        assert_eq!(classification.decision, "excluded");
        assert!(classification.reasons.contains(&"suburb".into()));
        let include = PetFilters {
            include_suburbs: true,
            ..PetFilters::default()
        };
        let (_, included) = analyze_listing(&suburb, &include);
        assert_eq!(included.decision, "suitable", "{included:?}");
    }

    #[test]
    fn real_olx_fixture_meets_acceptance_thresholds() {
        let raw = include_str!("../tests/fixtures/olx_pet_adoptions.json");
        let items: Vec<serde_json::Value> = serde_json::from_str(raw).unwrap();
        assert!(items.len() >= 300, "need at least 300 real listings");
        let filters = PetFilters::default();
        let mut true_positive = 0usize;
        let mut false_positive = 0usize;
        let mut false_negative = 0usize;
        let mut litter_tp = 0usize;
        let mut litter_fp = 0usize;
        for item in &items {
            let listing = Listing::from_value(item).unwrap();
            let (profile, classification) = analyze_listing(&listing, &filters);
            let labels = &item["labels"];
            let expected_free = labels["free_adoption"].as_bool().unwrap();
            let predicted_free = classification.decision != "excluded";
            match (expected_free, predicted_free) {
                (true, true) => true_positive += 1,
                (false, true) => false_positive += 1,
                (true, false) => false_negative += 1,
                _ => {}
            }
            if listing.price_type == PriceType::Fixed
                || listing.price_type == PriceType::Negotiable
                || listing.price_type == PriceType::Exchange
            {
                assert_eq!(
                    classification.decision, "excluded",
                    "paid listing leaked: {} {}",
                    item["id"], item["title"]
                );
            }
            let expected_litter = labels["litter_confirmed"].as_bool().unwrap();
            let predicted_litter = profile.litter_trained.state == FactState::Confirmed;
            if predicted_litter {
                if expected_litter {
                    litter_tp += 1;
                } else {
                    litter_fp += 1;
                }
            }
        }
        let precision = true_positive as f64 / (true_positive + false_positive).max(1) as f64;
        let recall = true_positive as f64 / (true_positive + false_negative).max(1) as f64;
        let litter_precision = litter_tp as f64 / (litter_tp + litter_fp).max(1) as f64;
        assert!(precision >= 0.98, "free-adoption precision {precision}");
        assert!(recall >= 0.95, "free-adoption recall {recall}");
        assert!(
            litter_precision >= 0.98,
            "confirmed-litter precision {litter_precision}"
        );
        assert!(litter_tp >= 50, "fixture must cover confirmed litter cases");
    }
}
