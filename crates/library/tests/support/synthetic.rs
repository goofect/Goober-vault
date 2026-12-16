//! A synthetic, labeled corpus for ranking measurements (W8 L0). Every name is made of
//! neutral syllables, so nothing here is real domain content. The corpus and its labels
//! are deterministic for a given seed.

#![allow(dead_code)] // Shared with examples/l0_harness.rs, which reads only part of it.
use std::fs;
use std::path::Path;

const SYLLABLES: [&str; 24] = [
    "ka", "lo", "mi", "ne", "su", "ta", "ri", "vo", "pe", "da", "zu", "fi", "go", "ha", "ju", "be",
    "co", "xi", "wa", "ye", "nu", "so", "qe", "ro",
];

/// Common filler shared by every article, so word overlap alone is not enough.
const FILLER: [&str; 12] = [
    "group", "entry", "item", "part", "owner", "status", "order", "detail", "record", "level",
    "point", "kind",
];

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(
            seed.wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407),
        )
    }
    pub fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn word(rng: &mut Rng, syllables: usize) -> String {
    (0..syllables)
        .map(|_| SYLLABLES[rng.below(SYLLABLES.len())])
        .collect()
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

pub struct Article {
    pub id: String,
    pub title: String,
    pub alias: String,
    /// Words only this article uses, which a note can share without naming it.
    pub terms: Vec<String>,
}

pub struct LabeledNote {
    pub path: String,
    pub text: String,
    /// Article ids a reader would want suggested for this note.
    pub relevant: Vec<String>,
}

pub struct Corpus {
    pub articles: Vec<Article>,
    pub notes: Vec<LabeledNote>,
}

/// Writes `articles` Markdown articles to `dir` and returns them with `notes` labeled
/// notes. Each note names one article by title, one by alias, and describes a third
/// with its distinctive words only.
/// Names never repeat, so the word space (24 syllables, 3 to 5 per word) bounds the
/// corpus at about 6,000 articles per seed range; larger counts still fit 4-syllable
/// and 5-syllable spaces but titles share the 3-syllable space (13,824 words).
pub fn write_corpus(dir: &Path, articles: usize, notes: usize, seed: u64) -> Corpus {
    assert!(
        articles <= 12_000,
        "the synthetic word space holds about 12,000 articles"
    );
    let mut rng = Rng::new(seed);
    let mut used = std::collections::BTreeSet::new();
    let mut fresh = |rng: &mut Rng, syllables: usize| loop {
        let candidate = word(rng, syllables);
        if used.insert(candidate.clone()) {
            break candidate;
        }
    };
    let mut list = Vec::with_capacity(articles);
    for index in 0..articles {
        let title = format!(
            "{} {}",
            capital(&fresh(&mut rng, 3)),
            capital(&fresh(&mut rng, 4))
        );
        let alias = capital(&fresh(&mut rng, 4));
        let terms: Vec<String> = (0..4).map(|_| fresh(&mut rng, 5)).collect();
        list.push(Article {
            id: format!("a{index:05}"),
            title,
            alias,
            terms,
        });
    }
    fs::create_dir_all(dir).unwrap();
    for (index, article) in list.iter().enumerate() {
        let filler = |rng: &mut Rng| FILLER[rng.below(FILLER.len())];
        let linked = &list[(index + 1 + rng.below(articles - 1)) % articles];
        let mut body = format!(
            "---\naliases: [\"{}\"]\n---\n# {}\n\n{} is a {} of the {} {} with {} and {}.\n\n",
            article.alias,
            article.title,
            article.title,
            filler(&mut rng),
            article.terms[0],
            filler(&mut rng),
            article.terms[1],
            article.terms[2],
        );
        for _ in 0..6 {
            body.push_str(&format!(
                "The {} {} {} the {}. ",
                filler(&mut rng),
                article.terms[rng.below(4)],
                filler(&mut rng),
                filler(&mut rng)
            ));
        }
        body.push_str(&format!(
            "\n\nSee [{}]({}.md) and {}.\n",
            linked.title, linked.id, article.terms[3]
        ));
        fs::write(dir.join(format!("{}.md", article.id)), body).unwrap();
    }
    let mut labeled = Vec::with_capacity(notes);
    for index in 0..notes {
        let pick = |rng: &mut Rng| rng.below(articles);
        let (named, aliased, described) = (pick(&mut rng), pick(&mut rng), pick(&mut rng));
        let text = format!(
            "# Note {index}\n\nWorking on the {} with {} today.\n\nAlso relevant: {}.\n\nThe {} and {} came up in the {} {}.\n",
            FILLER[index % FILLER.len()],
            list[named].title,
            list[aliased].alias,
            list[described].terms[0],
            list[described].terms[1],
            list[described].terms[2],
            FILLER[(index + 3) % FILLER.len()],
        );
        let mut relevant = vec![
            list[named].id.clone(),
            list[aliased].id.clone(),
            list[described].id.clone(),
        ];
        relevant.dedup();
        labeled.push(LabeledNote {
            path: format!("note-{index}.md"),
            text,
            relevant,
        });
    }
    Corpus {
        articles: list,
        notes: labeled,
    }
}
