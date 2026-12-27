//! What a person types reaches a note as typed. macOS otherwise swaps straight quotes and
//! double hyphens for typographic ones, in code and YAML too, and no page attribute stops it.

use objc2_foundation::{NSString, NSUserDefaults};

/// Turns the system's substitutions off for this app only, before any web view reads them.
/// WebKit reads the `Web…` keys and AppKit's own fields the `NS…` ones.
pub(crate) fn keep_typed_text() {
    let defaults = NSUserDefaults::standardUserDefaults();
    for name in [
        "AutomaticQuoteSubstitutionEnabled",
        "AutomaticDashSubstitutionEnabled",
        "AutomaticTextReplacementEnabled",
        "AutomaticSpellingCorrectionEnabled",
    ] {
        for prefix in ["NS", "Web"] {
            defaults.setBool_forKey(false, &NSString::from_str(&format!("{prefix}{name}")));
        }
    }
}
