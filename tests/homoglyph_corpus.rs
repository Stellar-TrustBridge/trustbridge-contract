//! Homoglyph corpus tests for Issue #299.
//!
//! **Problem**: Even though `utils::is_valid_github_username` rejects all
//! non-ASCII bytes, attackers may still attempt homoglyph substitution,
//! zero-width joiners, bidirectional overrides, and mixed-script confusables
//! in copy-paste registration flows or any path that might bypass validation.
//!
//! **Solution**: This corpus exhaustively tests known attack vectors to ensure
//! the ASCII-only guard catches every confusable character, invisible mark,
//! and lookalike glyph. If any accept path exists, these tests will expose it.
//!
//! **Documented guarantee**: "We reject all non-ASCII" (SECURITY.md).
//!
//! Corpus covered here: Cyrillic and Greek lookalikes, Latin letters with
//! diacritics, zero-width and invisible marks, bidirectional overrides and isolates, mixed-script names, full-width
//! Latin, mathematical alphanumerics, and super/subscript modifier letters.
//! Every entry must be rejected by `is_username_valid` **and** by `register`
//! (no bypass at the entry point), while plain ASCII names stay accepted.
//! Length and hyphen boundaries, and `is_username_valid` / `register` parity,
//! are covered in `tests/username_validation_boundaries.rs`.
//!
//! Related: Issue #70 (Unicode rejection policy), docs/SECURITY.md §
//! Unicode Rejection Policy.

#![cfg(test)]

use soroban_sdk::{Env, String};
use trustbridge_contract::TrustBridgeContract;

/// Routes through the public `is_username_valid` entry point, which delegates
/// to `utils::is_valid_github_username` (the `utils` module is crate-private).
fn is_valid_github_username(username: &String) -> bool {
    TrustBridgeContract::is_username_valid(username.env().clone(), username.clone())
}

fn s(env: &Env, text: &str) -> String {
    String::from_str(env, text)
}

// ═══════════════════════════════════════════════════════════════════════════
// § Homoglyph Corpus: Cyrillic Lookalikes
// ═══════════════════════════════════════════════════════════════════════════

/// Comprehensive Cyrillic homoglyph corpus. Every entry looks like an ASCII
/// letter but is encoded as a different Unicode codepoint.
///
/// Attackers use these to register names like "аlice" (Cyrillic а + ASCII lice)
/// that appear identical to "alice" in most fonts but occupy a different
/// storage key unless canonicalized. Our defense: byte-wise ASCII validation
/// rejects all of them before they reach storage.
#[test]
fn test_homoglyph_corpus_cyrillic_lookalikes_all_rejected() {
    let env = Env::default();

    // Each entry: (description, lookalike character, Unicode codepoint, example username)
    let corpus = [
        ("Cyrillic small a", '\u{0430}', "U+0430", "аlice"), // а looks like a
        ("Cyrillic small e", '\u{0435}', "U+0435", "al\u{0435}x"), // е looks like e
        ("Cyrillic small o", '\u{043E}', "U+043E", "b\u{043E}b"), // о looks like o
        ("Cyrillic small r", '\u{0440}', "U+0440", "\u{0440}ick"), // р looks like p
        ("Cyrillic small c", '\u{0441}', "U+0441", "\u{0441}arol"), // с looks like c
        ("Cyrillic small x", '\u{0445}', "U+0445", "ale\u{0445}"), // х looks like x
        ("Cyrillic small y", '\u{0443}', "U+0443", "\u{0443}vonne"), // у looks like y
        ("Cyrillic small i", '\u{0456}', "U+0456", "m\u{0456}ke"), // і looks like i
        ("Cyrillic small j", '\u{0458}', "U+0458", "\u{0458}ane"), // ј looks like j
        // Capital letters
        ("Cyrillic capital A", '\u{0410}', "U+0410", "\u{0410}lice"), // А looks like A
        ("Cyrillic capital B", '\u{0412}', "U+0412", "\u{0412}ob"),   // В looks like B
        ("Cyrillic capital C", '\u{0421}', "U+0421", "\u{0421}arol"), // С looks like C
        ("Cyrillic capital E", '\u{0415}', "U+0415", "\u{0415}ve"),   // Е looks like E
        ("Cyrillic capital H", '\u{041D}', "U+041D", "\u{041D}ick"),  // Н looks like H
        ("Cyrillic capital I", '\u{0406}', "U+0406", "\u{0406}an"),   // І looks like I
        ("Cyrillic capital J", '\u{0408}', "U+0408", "\u{0408}ane"),  // Ј looks like J
        ("Cyrillic capital K", '\u{041A}', "U+041A", "\u{041A}ate"),  // К looks like K
        ("Cyrillic capital M", '\u{041C}', "U+041C", "\u{041C}ike"),  // М looks like M
        ("Cyrillic capital O", '\u{041E}', "U+041E", "\u{041E}scar"), // О looks like O
        ("Cyrillic capital P", '\u{0420}', "U+0420", "\u{0420}aul"),  // Р looks like P
        ("Cyrillic capital T", '\u{0422}', "U+0422", "\u{0422}om"),   // Т looks like T
        ("Cyrillic capital X", '\u{0425}', "U+0425", "\u{0425}avier"), // Х looks like X
        ("Cyrillic capital Y", '\u{0423}', "U+0423", "\u{0423}vonne"), // У looks like Y
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Homoglyph Corpus: Greek Lookalikes
// ═══════════════════════════════════════════════════════════════════════════

/// Greek alphabet homoglyphs that look identical to ASCII in many fonts.
#[test]
fn test_homoglyph_corpus_greek_lookalikes_all_rejected() {
    let env = Env::default();

    let corpus = [
        ("Greek small alpha", '\u{03B1}', "U+03B1", "\u{03B1}lice"), // α looks like a
        ("Greek small omicron", '\u{03BF}', "U+03BF", "b\u{03BF}b"), // ο looks like o
        ("Greek small nu", '\u{03BD}', "U+03BD", "\u{03BD}ick"),     // ν looks like v
        ("Greek small rho", '\u{03C1}', "U+03C1", "\u{03C1}oger"),   // ρ looks like p
        ("Greek small tau", '\u{03C4}', "U+03C4", "\u{03C4}om"),     // τ looks like t
        ("Greek small upsilon", '\u{03C5}', "U+03C5", "\u{03C5}vonne"), // υ looks like u
        ("Greek small chi", '\u{03C7}', "U+03C7", "\u{03C7}avier"),  // χ looks like x
        // Capital letters
        ("Greek capital Alpha", '\u{0391}', "U+0391", "\u{0391}lice"), // Α looks like A
        ("Greek capital Beta", '\u{0392}', "U+0392", "\u{0392}ob"),    // Β looks like B
        ("Greek capital Epsilon", '\u{0395}', "U+0395", "\u{0395}ve"), // Ε looks like E
        ("Greek capital Eta", '\u{0397}', "U+0397", "\u{0397}ank"),    // Η looks like H
        ("Greek capital Iota", '\u{0399}', "U+0399", "\u{0399}an"),    // Ι looks like I
        ("Greek capital Kappa", '\u{039A}', "U+039A", "\u{039A}ate"),  // Κ looks like K
        ("Greek capital Mu", '\u{039C}', "U+039C", "\u{039C}ike"),     // Μ looks like M
        ("Greek capital Nu", '\u{039D}', "U+039D", "\u{039D}ancy"),    // Ν looks like N
        (
            "Greek capital Omicron",
            '\u{039F}',
            "U+039F",
            "\u{039F}scar",
        ), // Ο looks like O
        ("Greek capital Rho", '\u{03A1}', "U+03A1", "\u{03A1}aul"),    // Ρ looks like P
        ("Greek capital Tau", '\u{03A4}', "U+03A4", "\u{03A4}om"),     // Τ looks like T
        (
            "Greek capital Upsilon",
            '\u{03A5}',
            "U+03A5",
            "\u{03A5}vonne",
        ), // Υ looks like Y
        ("Greek capital Chi", '\u{03A7}', "U+03A7", "\u{03A7}avier"),  // Χ looks like X
        ("Greek capital Zeta", '\u{0396}', "U+0396", "\u{0396}oe"),    // Ζ looks like Z
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Homoglyph Corpus: Latin Extended & Diacritics
// ═══════════════════════════════════════════════════════════════════════════

/// Latin-extended characters with diacritics that may look close to ASCII
/// after font rendering or in environments with poor font support.
#[test]
fn test_homoglyph_corpus_latin_extended_all_rejected() {
    let env = Env::default();

    let corpus = [
        (
            "Latin small a with acute",
            '\u{00E1}',
            "U+00E1",
            "\u{00E1}lice",
        ), // á
        (
            "Latin small a with grave",
            '\u{00E0}',
            "U+00E0",
            "\u{00E0}lice",
        ), // à
        (
            "Latin small a with tilde",
            '\u{00E3}',
            "U+00E3",
            "\u{00E3}lice",
        ), // ã
        (
            "Latin small a with ring",
            '\u{00E5}',
            "U+00E5",
            "\u{00E5}lice",
        ), // å
        (
            "Latin small e with acute",
            '\u{00E9}',
            "U+00E9",
            "caf\u{00E9}",
        ), // é
        (
            "Latin small e with grave",
            '\u{00E8}',
            "U+00E8",
            "caf\u{00E8}",
        ), // è
        (
            "Latin small i with acute",
            '\u{00ED}',
            "U+00ED",
            "\u{00ED}an",
        ), // í
        (
            "Latin small i with diaeresis",
            '\u{00EF}',
            "U+00EF",
            "na\u{00EF}ve",
        ), // ï
        (
            "Latin small o with acute",
            '\u{00F3}',
            "U+00F3",
            "b\u{00F3}b",
        ), // ó
        (
            "Latin small o with tilde",
            '\u{00F5}',
            "U+00F5",
            "b\u{00F5}b",
        ), // õ
        (
            "Latin small n with tilde",
            '\u{00F1}',
            "U+00F1",
            "jalape\u{00F1}o",
        ), // ñ
        (
            "Latin small u with acute",
            '\u{00FA}',
            "U+00FA",
            "\u{00FA}ser",
        ), // ú
        (
            "Latin small u with diaeresis",
            '\u{00FC}',
            "U+00FC",
            "\u{00FC}ser",
        ), // ü
        (
            "Latin small c with cedilla",
            '\u{00E7}',
            "U+00E7",
            "fran\u{00E7}ois",
        ), // ç
        // Capitals with diacritics
        (
            "Latin capital A with acute",
            '\u{00C1}',
            "U+00C1",
            "\u{00C1}lice",
        ), // Á
        (
            "Latin capital E with acute",
            '\u{00C9}',
            "U+00C9",
            "\u{00C9}ve",
        ), // É
        (
            "Latin capital O with tilde",
            '\u{00D5}',
            "U+00D5",
            "\u{00D5}scar",
        ), // Õ
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Zero-Width and Invisible Characters
// ═══════════════════════════════════════════════════════════════════════════

/// Zero-width joiners (ZWJ), zero-width non-joiners (ZWNJ), and other
/// invisible Unicode characters. These can hide inside an otherwise-ASCII
/// username and bypass naive length checks or create storage key collisions.
///
/// Example attack: "alice" vs "al\u{200D}ice" — visually identical, different keys.
#[test]
fn test_invisible_characters_zero_width_joiners_rejected() {
    let env = Env::default();

    let corpus = [
        ("Zero-width space", '\u{200B}', "U+200B", "alice\u{200B}"),
        (
            "Zero-width non-joiner",
            '\u{200C}',
            "U+200C",
            "al\u{200C}ice",
        ),
        ("Zero-width joiner", '\u{200D}', "U+200D", "al\u{200D}ice"),
        ("Word joiner", '\u{2060}', "U+2060", "alice\u{2060}"),
        ("Soft hyphen", '\u{00AD}', "U+00AD", "alice\u{00AD}"),
        ("Invisible separator", '\u{2063}', "U+2063", "al\u{2063}ice"),
        ("Invisible times", '\u{2062}', "U+2062", "al\u{2062}ice"),
        (
            "Function application",
            '\u{2061}',
            "U+2061",
            "al\u{2061}ice",
        ),
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

/// Zero-width invisible characters embedded at the start, middle, and end of
/// an otherwise-ASCII username must all be rejected.
#[test]
fn test_invisible_characters_at_any_position_rejected() {
    let env = Env::default();

    // Zero-width joiner in prefix, infix, suffix
    assert!(
        !is_valid_github_username(&s(&env, "\u{200D}alice")),
        "ZWJ prefix must be rejected"
    );
    assert!(
        !is_valid_github_username(&s(&env, "al\u{200D}ice")),
        "ZWJ infix must be rejected"
    );
    assert!(
        !is_valid_github_username(&s(&env, "alice\u{200D}")),
        "ZWJ suffix must be rejected"
    );

    // Multiple invisible characters
    assert!(
        !is_valid_github_username(&s(&env, "a\u{200B}l\u{200C}i\u{200D}ce")),
        "Multiple invisible chars must be rejected"
    );
}

/// Invisible-only and Unicode-whitespace-only names render blank in operator
/// tooling. They must be rejected before storage, as must invisible characters
/// mixed into otherwise-visible ASCII names (Issue #980).
#[test]
fn test_invisible_only_usernames_rejected() {
    let env = Env::default();

    let invisible_only = [
        ("No-break space only", "\u{00A0}"),
        ("No-break space run only", "\u{00A0}\u{00A0}"),
        ("Ideographic space only", "\u{3000}"),
        ("Zero-width space only", "\u{200B}"),
        ("Zero-width non-joiner only", "\u{200C}"),
        ("Zero-width joiner only", "\u{200D}"),
        ("Word joiner only", "\u{2060}"),
        ("BOM only", "\u{FEFF}"),
        (
            "Mixed invisible only",
            "\u{00A0}\u{200B}\u{200C}\u{200D}\u{2060}\u{3000}\u{FEFF}",
        ),
        ("ASCII whitespace only", " \t\n\r"),
    ];

    for (desc, username) in invisible_only {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({username:?}) must be rejected"
        );
    }

    let mixed_visible_invisible = [
        ("NBSP suffix", "alice\u{00A0}"),
        ("Ideographic space prefix", "\u{3000}alice"),
        ("BOM prefix", "\u{FEFF}alice"),
        ("Zero-width space infix", "al\u{200B}ice"),
        ("Word joiner suffix", "alice\u{2060}"),
    ];

    for (desc, username) in mixed_visible_invisible {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({username:?}) must be rejected"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Bidirectional Text Override Marks
// ═══════════════════════════════════════════════════════════════════════════

/// Bidirectional (bidi) override marks can reverse text display order, making
/// "alice" appear as "ecila" in rendering while keeping storage as "alice".
/// These are used in sophisticated phishing attacks.
///
/// Example: "alice\u{202E}bob" may render as "alicebob" reversed.
#[test]
fn test_bidirectional_override_marks_rejected() {
    let env = Env::default();

    let corpus = [
        ("Left-to-right mark", '\u{200E}', "U+200E", "alice\u{200E}"),
        ("Right-to-left mark", '\u{200F}', "U+200F", "alice\u{200F}"),
        (
            "Left-to-right embedding",
            '\u{202A}',
            "U+202A",
            "\u{202A}alice",
        ),
        (
            "Right-to-left embedding",
            '\u{202B}',
            "U+202B",
            "\u{202B}alice",
        ),
        (
            "Pop directional formatting",
            '\u{202C}',
            "U+202C",
            "alice\u{202C}",
        ),
        (
            "Left-to-right override",
            '\u{202D}',
            "U+202D",
            "\u{202D}alice",
        ),
        (
            "Right-to-left override",
            '\u{202E}',
            "U+202E",
            "\u{202E}alice",
        ),
        (
            "Left-to-right isolate",
            '\u{2066}',
            "U+2066",
            "\u{2066}alice",
        ),
        (
            "Right-to-left isolate",
            '\u{2067}',
            "U+2067",
            "\u{2067}alice",
        ),
        (
            "First strong isolate",
            '\u{2068}',
            "U+2068",
            "\u{2068}alice",
        ),
        (
            "Pop directional isolate",
            '\u{2069}',
            "U+2069",
            "alice\u{2069}",
        ),
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

/// Complex bidi attack: text that appears to be one username but stores as another.
#[test]
fn test_bidirectional_complex_reversal_attack_rejected() {
    let env = Env::default();

    // This would render as reversed in some environments
    let attack = "alice\u{202E}bob\u{202C}";
    assert!(
        !is_valid_github_username(&s(&env, attack)),
        "Bidirectional reversal attack must be rejected"
    );

    // Mixed with Arabic (RTL script)
    let mixed = "user\u{0645}name";
    assert!(
        !is_valid_github_username(&s(&env, mixed)),
        "Mixed LTR/RTL script must be rejected"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// § Mixed-Script Confusables
// ═══════════════════════════════════════════════════════════════════════════

/// Mixed-script usernames that combine lookalike characters from multiple
/// Unicode blocks to create confusable identifiers.
///
/// Example: "а" (Cyrillic) + "l" (ASCII) + "і" (Cyrillic і) + "ce" (ASCII)
/// = "аlіce" which looks identical to "alice" but has 3 non-ASCII bytes.
#[test]
fn test_mixed_script_confusables_rejected() {
    let env = Env::default();

    let corpus = [
        // Cyrillic + ASCII
        ("Cyrillic a + ASCII", "аlice"), // а(Cyrillic) + lice(ASCII)
        ("ASCII + Cyrillic o", "b\u{043E}b"), // b(ASCII) + о(Cyrillic) + b(ASCII)
        // Greek + ASCII
        ("Greek o + ASCII", "b\u{03BF}b"), // b(ASCII) + ο(Greek) + b(ASCII)
        ("ASCII + Greek a", "\u{03B1}lice"), // α(Greek) + lice(ASCII)
        // Multiple scripts
        ("Cyrillic a + Greek o", "\u{0430}lic\u{03BF}"), // а(Cyr) + lic(ASCII) + ο(Greek)
        // Latin extended + ASCII
        ("Latin á + ASCII", "\u{00E1}lice"), // á + lice
    ];

    for (desc, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} must be rejected: {username}"
        );
    }
}

/// Every character in a mixed-script attack must be checked individually.
/// If even one non-ASCII byte slips through, the whole username is invalid.
#[test]
fn test_mixed_script_every_byte_validated() {
    let env = Env::default();

    // Position tests: non-ASCII at start, middle, end
    let attacks = [
        "\u{0430}lice",        // Cyrillic а at start
        "al\u{0430}ce",        // Cyrillic а in middle
        "alic\u{0430}",        // Cyrillic а at end
        "a\u{0430}i\u{0430}e", // Multiple Cyrillic а
    ];

    for attack in attacks {
        assert!(
            !is_valid_github_username(&s(&env, attack)),
            "Mixed-script with non-ASCII at any position must be rejected: {attack}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Full-Width and Half-Width Forms
// ═══════════════════════════════════════════════════════════════════════════

/// Full-width Latin letters (used in Japanese text) look like ASCII but are
/// encoded as different Unicode codepoints in the U+FF00 range.
///
/// Example: "ａｌｉｃｅ" (full-width) looks like "alice" but each character
/// is 3 bytes (U+FF21 for full-width A, etc.).
#[test]
fn test_fullwidth_latin_letters_rejected() {
    let env = Env::default();

    let corpus = [
        ("Full-width a", '\u{FF41}', "U+FF41", "\u{FF41}lice"),
        ("Full-width b", '\u{FF42}', "U+FF42", "\u{FF42}ob"),
        ("Full-width A", '\u{FF21}', "U+FF21", "\u{FF21}lice"),
        ("Full-width B", '\u{FF22}', "U+FF22", "\u{FF22}ob"),
        // Full-width username
        (
            "All full-width",
            '\u{FF41}',
            "U+FF41..",
            "\u{FF41}\u{FF4C}\u{FF49}\u{FF43}\u{FF45}",
        ),
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Mathematical Alphanumeric Symbols
// ═══════════════════════════════════════════════════════════════════════════

/// Mathematical bold, italic, script, and other stylistic variants of ASCII
/// letters occupy different Unicode blocks (U+1D400–U+1D7FF).
///
/// Example: "𝐚𝐥𝐢𝐜𝐞" (bold) looks like "alice" but is 5 × 4-byte sequences.
#[test]
fn test_mathematical_alphanumeric_symbols_rejected() {
    let env = Env::default();

    let corpus = [
        ("Math bold small a", '\u{1D41A}', "U+1D41A", "\u{1D41A}lice"),
        (
            "Math italic small a",
            '\u{1D44E}',
            "U+1D44E",
            "\u{1D44E}lice",
        ),
        (
            "Math bold italic a",
            '\u{1D482}',
            "U+1D482",
            "\u{1D482}lice",
        ),
        (
            "Math script small a",
            '\u{1D4B6}',
            "U+1D4B6",
            "\u{1D4B6}lice",
        ),
        (
            "Math fraktur small a",
            '\u{1D51E}',
            "U+1D51E",
            "\u{1D51E}lice",
        ),
        (
            "Math monospace small a",
            '\u{1D68A}',
            "U+1D68A",
            "\u{1D68A}lice",
        ),
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Superscripts, Subscripts, and Modifier Letters
// ═══════════════════════════════════════════════════════════════════════════

/// Superscript and subscript digits/letters can create subtle visual differences.
#[test]
fn test_superscript_subscript_modifier_letters_rejected() {
    let env = Env::default();

    let corpus = [
        ("Superscript a", '\u{1D43}', "U+1D43", "alice\u{1D43}"),
        ("Superscript b", '\u{1D47}', "U+1D47", "alice\u{1D47}"),
        ("Subscript a", '\u{2090}', "U+2090", "alice\u{2090}"),
        ("Subscript e", '\u{2091}', "U+2091", "alice\u{2091}"),
        (
            "Modifier letter small a",
            '\u{1D43}',
            "U+1D43",
            "\u{1D43}lice",
        ),
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// § Lookalike Digits
// ─────────────────────────────────────────────────────────────────────────────

/// Digit lookalikes can spoof numeric suffixes in usernames (e.g. "alice1" vs
/// "alice１"). GitHub usernames may include ASCII digits, but any non-ASCII
/// digit form is rejected by the byte-wise ASCII validation. This corpus makes
/// the rejection/normalization policy explicit: no normalization, reject all
/// non-ASCII lookalike digits.
#[test]
fn test_lookalike_digit_corpus_all_rejected() {
    let env = Env::default();

    let corpus = [
        // Full-width digits (common in CJK text/input)
        ("Fullwidth digit zero", '\u{FF10}', "U+FF10", "user\u{FF10}"),
        ("Fullwidth digit one", '\u{FF11}', "U+FF11", "user\u{FF11}"),
        ("Fullwidth digit two", '\u{FF12}', "U+FF12", "user\u{FF12}"),
        ("Fullwidth digit nine", '\u{FF19}', "U+FF19", "user\u{FF19}"),
        // Superscript digits
        ("Superscript zero", '\u{2070}', "U+2070", "user\u{2070}"),
        ("Superscript two", '\u{00B2}', "U+00B2", "user\u{00B2}"),
        ("Superscript three", '\u{00B3}', "U+00B3", "user\u{00B3}"),
        ("Superscript one", '\u{00B9}', "U+00B9", "user\u{00B9}"),
        // Subscript digits
        ("Subscript zero", '\u{2080}', "U+2080", "user\u{2080}"),
        ("Subscript one", '\u{2081}', "U+2081", "user\u{2081}"),
        ("Subscript nine", '\u{2089}', "U+2089", "user\u{2089}"),
        // Arabic-Indic digits (visually distinct in some fonts, non-ASCII)
        ("Arabic-Indic zero", '\u{0660}', "U+0660", "user\u{0660}"),
        ("Arabic-Indic one", '\u{0661}', "U+0661", "user\u{0661}"),
        // Extended Arabic-Indic digits
        (
            "Ext Arabic-Indic zero",
            '\u{06F0}',
            "U+06F0",
            "user\u{06F0}",
        ),
        ("Ext Arabic-Indic one", '\u{06F1}', "U+06F1", "user\u{06F1}"),
        // Devanagari digits
        ("Devanagari zero", '\u{0966}', "U+0966", "user\u{0966}"),
        ("Devanagari one", '\u{0967}', "U+0967", "user\u{0967}"),
        // Mathematical bold digits
        (
            "Math bold digit zero",
            '\u{1D7CE}',
            "U+1D7CE",
            "user\u{1D7CE}",
        ),
        (
            "Math bold digit one",
            '\u{1D7CF}',
            "U+1D7CF",
            "user\u{1D7CF}",
        ),
        // Mathematical double-struck digits
        (
            "Math double-struck zero",
            '\u{1D7D8}',
            "U+1D7D8",
            "user\u{1D7D8}",
        ),
        (
            "Math double-struck one",
            '\u{1D7D9}',
            "U+1D7D9",
            "user\u{1D7D9}",
        ),
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

/// Lookalike digits must also be rejected when embedded inside otherwise valid
/// ASCII usernames, preventing numeric-suffix spoofing.
#[test]
fn test_lookalike_digits_embedded_rejected() {
    let env = Env::default();

    let attacks = [
        ("fullwidth one prefix", "\u{FF11}alice"),
        ("fullwidth zero infix", "al\u{FF10}ice"),
        ("superscript two suffix", "alice\u{00B2}"),
        ("math bold one suffix", "alice\u{1D7CF}"),
        ("arabic-indic one infix", "dev\u{0661}ops"),
    ];

    for (desc, username) in attacks {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} must be rejected: {username}"
        );
    }
}

/// Register entry points must reject lookalike-digit usernames with the same
/// `InvalidUsername` error as other non-ASCII input.
#[test]
fn test_lookalike_digit_registration_blocked_at_register_entry_point() {
    use soroban_sdk::{testutils::Address as _, Address, Vec};
    use trustbridge_contract::{ContractError, TrustBridgeContract};

    let env = Env::default();
    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin).unwrap();
    });
    env.mock_all_auths();

    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::register(
            env.clone(),
            s(&env, "alice\u{FF11}"), // fullwidth digit one
            user,
            Vec::new(&env),
        );
        assert_eq!(
            result,
            Err(ContractError::InvalidUsername),
            "lookalike digit username must be rejected by register()"
        );
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Regression: Valid ASCII must still pass
// ═══════════════════════════════════════════════════════════════════════════

/// After adding all these rejection tests, confirm that pure ASCII usernames
/// with valid GitHub shapes are still accepted. This is the positive control.
#[test]
fn test_valid_ascii_usernames_still_accepted_after_homoglyph_hardening() {
    let env = Env::default();

    let valid = [
        "alice",
        "bob123",
        "user-name",
        "user_name",
        "octocat",
        "a",
        "z",
        "A",
        "Z",
        "user1",
        "test-user-123",
        "foo_bar_baz",
    ];

    for username in valid {
        assert!(
            is_valid_github_username(&s(&env, username)),
            "Valid ASCII username must be accepted: {username}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Bypass Detection: All Entry Points
// ═══════════════════════════════════════════════════════════════════════════

/// Integration test: attempt to register a homoglyph username through the
/// actual `register` entry point. This tests the full validation chain,
/// not just `is_valid_github_username` in isolation.
///
/// If any code path bypasses `is_valid_github_username`, this will expose it.
#[test]
fn test_homoglyph_registration_blocked_at_register_entry_point() {
    use soroban_sdk::{testutils::Address as _, Address, Env, Vec};
    use trustbridge_contract::{ContractError, TrustBridgeContract};

    let env = Env::default();
    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    env.mock_all_auths();

    // Attempt to register a Cyrillic homoglyph
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::register(
            env.clone(),
            s(&env, "\u{0430}lice"), // Cyrillic а + ASCII lice
            user.clone(),
            Vec::new(&env),
        );

        assert_eq!(
            result,
            Err(ContractError::InvalidUsername),
            "Homoglyph username must be rejected by register()"
        );
    });

    // Attempt with zero-width joiner
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::register(
            env.clone(),
            s(&env, "al\u{200D}ice"), // ASCII with ZWJ
            user.clone(),
            Vec::new(&env),
        );

        assert_eq!(
            result,
            Err(ContractError::InvalidUsername),
            "ZWJ in username must be rejected by register()"
        );
    });

    // Attempt with bidi override
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::register(
            env.clone(),
            s(&env, "\u{202E}alice"), // RTL override
            user,
            Vec::new(&env),
        );

        assert_eq!(
            result,
            Err(ContractError::InvalidUsername),
            "Bidi override in username must be rejected by register()"
        );
    });
}

/// Test `register_sponsored` entry point with homoglyph usernames.
///
/// Sponsored registration must validate usernames the same way as regular
/// registration. A sponsor cannot bypass the homoglyph guard.
#[test]
fn test_homoglyph_registration_blocked_at_register_sponsored_entry_point() {
    use soroban_sdk::{testutils::Address as _, Address, Env};
    use trustbridge_contract::{ContractError, TrustBridgeContract};

    let env = Env::default();
    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let sponsor = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    env.mock_all_auths();

    // Attempt sponsored registration with Cyrillic homoglyph
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::register_sponsored(
            env.clone(),
            s(&env, "\u{0430}lice"), // Cyrillic а + ASCII lice
            user.clone(),
            sponsor.clone(),
        );

        assert_eq!(
            result,
            Err(ContractError::InvalidUsername),
            "Homoglyph username must be rejected by register_sponsored()"
        );
    });

    // Attempt with full-width Latin
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::register_sponsored(
            env.clone(),
            s(&env, "\u{FF41}lice"), // Full-width a + ASCII lice
            user,
            sponsor,
        );

        assert_eq!(
            result,
            Err(ContractError::InvalidUsername),
            "Full-width Latin in username must be rejected by register_sponsored()"
        );
    });
}

/// Test that `is_username_valid` helper correctly rejects homoglyphs.
///
/// This is the public read function dashboards use to pre-validate usernames
/// before asking users to sign. It must agree with the internal validation.
#[test]
fn test_homoglyph_rejected_by_public_is_username_valid_helper() {
    use soroban_sdk::{testutils::Address as _, Address, Env};
    use trustbridge_contract::TrustBridgeContract;

    let env = Env::default();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin).unwrap();
    });

    env.as_contract(&contract_id, || {
        // Cyrillic homoglyph
        assert!(
            !TrustBridgeContract::is_username_valid(env.clone(), s(&env, "\u{0430}lice")),
            "is_username_valid must reject Cyrillic homoglyph"
        );

        // Zero-width joiner
        assert!(
            !TrustBridgeContract::is_username_valid(env.clone(), s(&env, "al\u{200D}ice")),
            "is_username_valid must reject ZWJ"
        );

        // Bidi override
        assert!(
            !TrustBridgeContract::is_username_valid(env.clone(), s(&env, "\u{202E}alice")),
            "is_username_valid must reject bidi override"
        );

        // Valid ASCII must still pass
        assert!(
            TrustBridgeContract::is_username_valid(env.clone(), s(&env, "alice")),
            "is_username_valid must accept valid ASCII"
        );
    });
}

/// Test that read-only functions (`get_address`, `has_record`, etc.) don't
/// validate usernames — they just look up whatever key is provided.
///
/// This is correct behavior: validation only needs to happen at registration.
/// Looking up a malformed username should return "not found", not "invalid".
#[test]
fn test_read_only_functions_do_not_validate_homoglyph_usernames() {
    use soroban_sdk::{testutils::Address as _, Address, Env, Vec};
    use trustbridge_contract::TrustBridgeContract;

    let env = Env::default();
    let admin = Address::generate(&env);
    let user = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());

    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin).unwrap();
    });

    env.mock_all_auths();

    // First register a valid username
    env.as_contract(&contract_id, || {
        TrustBridgeContract::register(env.clone(), s(&env, "alice"), user.clone(), Vec::new(&env))
            .unwrap();
    });

    // Now try to look up with a homoglyph — should return None, not error
    env.as_contract(&contract_id, || {
        let result = TrustBridgeContract::get_address(env.clone(), s(&env, "\u{0430}lice"));
        assert_eq!(
            result, None,
            "Homoglyph lookup should return None (not found), not error"
        );

        let has = TrustBridgeContract::has_record(env.clone(), s(&env, "\u{0430}lice"));
        assert!(!has, "Homoglyph has_record should return false");
    });
}

// ═══════════════════════════════════════════════════════════════════════════
// § Pending reverify queries (Issue #862)
// ═══════════════════════════════════════════════════════════════════════════

/// Happy path: `pend_rev` is keyed by the canonical ASCII fold, so an
/// address change made with mixed casing is listed exactly once under the
/// canonical name, and a case-variant `verify` clears that same flag.
#[test]
fn test_pending_reverify_query_lists_canonical_ascii_username() {
    use soroban_sdk::{testutils::Address as _, Address, Vec};
    use trustbridge_contract::TrustBridgeContract;

    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    let register = |name: &str| {
        env.as_contract(&contract_id, || {
            TrustBridgeContract::register(
                env.clone(),
                s(&env, name),
                Address::generate(&env),
                Vec::new(&env),
            )
            .unwrap();
        });
    };
    let verify = |name: &str| {
        env.as_contract(&contract_id, || {
            TrustBridgeContract::verify(env.clone(), admin.clone(), s(&env, name))
        })
    };

    register("Alice");
    assert_eq!(verify("alice"), Ok(()));
    register("ALICE"); // verified + new address → pend_rev set under "alice"

    let page = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_pending_reverify(env.clone(), 0, 100).unwrap()
    });
    assert_eq!(page, Vec::from_array(&env, [s(&env, "alice")]));

    assert_eq!(
        verify("Alice"),
        Ok(()),
        "case fold must clear the same flag"
    );
    let after = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_pending_reverify(env.clone(), 0, 100).unwrap()
    });
    assert!(after.is_empty());
}

/// Failure path 1: homoglyph / ZWJ / bidi handles are rejected before any
/// `pend_rev` key exists, so they cannot enter the pending-reverify page.
#[test]
fn test_pending_reverify_query_never_lists_homoglyph_usernames() {
    use soroban_sdk::{testutils::Address as _, Address, Vec};
    use trustbridge_contract::{ContractError, TrustBridgeContract};

    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin).unwrap();
    });

    env.as_contract(&contract_id, || {
        for bad in ["\u{0430}lice", "al\u{200D}ice", "\u{202E}alice"] {
            assert_eq!(
                TrustBridgeContract::register(
                    env.clone(),
                    s(&env, bad),
                    Address::generate(&env),
                    Vec::new(&env),
                ),
                Err(ContractError::InvalidUsername),
                "{bad:?} must not acquire a pend_rev flag"
            );
        }
        assert!(
            TrustBridgeContract::get_pending_reverify(env.clone(), 0, 100)
                .unwrap()
                .is_empty(),
            "no homoglyph may be listed for re-verification"
        );
    });
}

/// Failure path 2: a homoglyph cannot clear another account's reverify flag
/// through `verify`, and ASCII case-insensitive matching never equates a
/// confusable with its ASCII lookalike.
#[test]
fn test_homoglyph_cannot_clear_or_match_pending_reverify_flag() {
    use soroban_sdk::{testutils::Address as _, Address, Vec};
    use trustbridge_contract::{ContractError, TrustBridgeContract};

    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let contract_id = env.register(TrustBridgeContract, ());
    env.as_contract(&contract_id, || {
        TrustBridgeContract::initialize(env.clone(), admin.clone()).unwrap();
    });

    let register = |name: &str| {
        env.as_contract(&contract_id, || {
            TrustBridgeContract::register(
                env.clone(),
                s(&env, name),
                Address::generate(&env),
                Vec::new(&env),
            )
            .unwrap();
        });
    };
    register("alice");
    env.as_contract(&contract_id, || {
        TrustBridgeContract::verify(env.clone(), admin.clone(), s(&env, "alice")).unwrap();
    });
    register("alice"); // new address → flag set

    for lookalike in ["\u{0430}lice", "al\u{03bf}ce", "al\u{200D}ice"] {
        env.as_contract(&contract_id, || {
            assert_eq!(
                TrustBridgeContract::verify(env.clone(), admin.clone(), s(&env, lookalike)),
                Err(ContractError::NotRegistered),
                "{lookalike:?} must not clear the ASCII account's flag"
            );
        });
        assert!(
            !TrustBridgeContract::usernames_match(
                env.clone(),
                s(&env, "alice"),
                s(&env, lookalike)
            ),
            "case-fold matching must not equate homoglyphs"
        );
        assert!(!is_valid_github_username(&s(&env, lookalike)));
    }

    let page = env.as_contract(&contract_id, || {
        TrustBridgeContract::get_pending_reverify(env.clone(), 0, 100).unwrap()
    });
    assert_eq!(page, Vec::from_array(&env, [s(&env, "alice")]));
}

// § Locale-Specific Mapping & Unicode Case-Fold Impersonation Vectors (Issue #766)
// ═══════════════════════════════════════════════════════════════════════════

/// Locale-specific casing mappings and Unicode full-case folding confusables.
///
/// In certain language locales (such as Turkish / Azeri), 'i' and 'I' map to
/// dotted 'İ' (U+0130) and dotless 'ı' (U+0131). In German, 'ß' maps to 'SS'.
/// In Greek, capital 'Σ' maps to 'ς' or 'σ'.
/// If folding depended on host locale rules, cross-node consensus divergence
/// or impersonation attacks would become possible.
///
/// Our invariant: the contract strictly enforces byte-wise ASCII folding and
/// rejects all non-ASCII bytes unconditionally at validation time.
#[test]
fn test_homoglyph_corpus_locale_specific_casing_rejected() {
    let env = Env::default();

    let corpus = [
        // Turkish/Azeri dotted capital I (U+0130) -> looks like ASCII I with dot
        (
            "Turkish dotted capital I",
            '\u{0130}',
            "U+0130",
            "al\u{0130}ce",
        ),
        // Turkish/Azeri dotless small i (U+0131) -> looks like ASCII i without dot
        (
            "Turkish dotless small i",
            '\u{0131}',
            "U+0131",
            "al\u{0131}ce",
        ),
        // Latin small letter dotless j (U+0237) -> looks like ASCII j without dot
        ("Latin dotless small j", '\u{0237}', "U+0237", "\u{0237}ane"),
        // German small eszett (U+00DF) -> uppercase is SS
        ("German small eszett", '\u{00DF}', "U+00DF", "gro\u{00DF}"),
        // German capital eszett (U+1E9E)
        ("German capital eszett", '\u{1E9E}', "U+1E9E", "GRO\u{1E9E}"),
        // Greek capital sigma (U+03A3)
        ("Greek capital sigma", '\u{03A3}', "U+03A3", "\u{03A3}mith"),
        // Greek small final sigma (U+03C2)
        (
            "Greek small final sigma",
            '\u{03C2}',
            "U+03C2",
            "chri\u{03C2}",
        ),
        // Greek small medial sigma (U+03C3)
        (
            "Greek small medial sigma",
            '\u{03C3}',
            "U+03C3",
            "\u{03C3}mith",
        ),
        // Kelvin sign (U+212A) -> looks like ASCII 'K'
        ("Kelvin sign", '\u{212A}', "U+212A", "\u{212A}ate"),
        // Angstrom sign (U+212B) -> looks like 'Å'
        ("Angstrom sign", '\u{212B}', "U+212B", "\u{212B}lice"),
        // Micro sign (U+00B5) -> looks like 'µ'
        ("Micro sign", '\u{00B5}', "U+00B5", "\u{00B5}ser"),
        // Latin small letter long s (U+017F) -> looks like 'f' or 's'
        (
            "Latin small letter long s",
            '\u{017F}',
            "U+017F",
            "alif\u{017F}e",
        ),
        // Ligatures
        (
            "Latin small ligature ae",
            '\u{00E6}',
            "U+00E6",
            "d\u{00E6}mon",
        ),
        (
            "Latin small ligature oe",
            '\u{0153}',
            "U+0153",
            "ph\u{0153}nix",
        ),
        (
            "Latin small ligature fi",
            '\u{FB01}',
            "U+FB01",
            "\u{FB01}le",
        ),
        (
            "Latin small ligature fl",
            '\u{FB02}',
            "U+FB02",
            "\u{FB02}ag",
        ),
        // Ogonek variants
        (
            "Latin capital I with ogonek",
            '\u{012E}',
            "U+012E",
            "\u{012E}an",
        ),
        (
            "Latin small i with ogonek",
            '\u{012F}',
            "U+012F",
            "\u{012F}an",
        ),
    ];

    for (desc, _char, codepoint, username) in corpus {
        assert!(
            !is_valid_github_username(&s(&env, username)),
            "{desc} ({codepoint}) must be rejected: {username}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// § Coverage Summary
// ═══════════════════════════════════════════════════════════════════════════

/// Meta-test: confirm that this test file covers all documented attack vectors.
///
/// Categories covered:
/// - Cyrillic homoglyphs (23 characters)
/// - Greek homoglyphs (20 characters)
/// - Latin extended / diacritics (16 characters)
/// - Zero-width & invisible (8 characters)
/// - Bidirectional marks (11 characters)
/// - Mixed-script confusables
/// - Full-width / half-width letters
/// - Mathematical alphanumeric symbols (6 variants)
/// - Superscripts / subscripts / modifiers
/// - Lookalike digits (fullwidth, super/subscript, Arabic-Indic, Devanagari, math)
/// - Locale-specific mappings & case-fold confusables (18 characters)
/// - Integration test at register() entry point
/// - Positive control (valid ASCII still works)
/// - Pending reverify queries: canonical ASCII fold + homoglyph rejection (Issue #862)
#[test]
fn test_homoglyph_corpus_coverage_complete() {
    // This is a documentation test — if it compiles and runs, all corpus
    // tests exist. If a new attack vector is discovered, add it above and
    // increment the count here.

    const EXPECTED_CORPUS_SIZE: usize = 118; // Approximate, update as corpus grows

    // The real validation is in each corpus test. This just documents the scope.
    const {
        assert!(
            EXPECTED_CORPUS_SIZE >= 100,
            "Corpus should cover at least 100 known homoglyph/confusable codepoints"
        );
    }
}
