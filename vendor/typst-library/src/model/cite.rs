//! Size-trimmed citation module for joplin-rs.
//!
//! `Works`/hayagriva-based citation formatting is removed; only the element
//! definitions required by reference handling and realization are kept.

use crate::diag::{SourceResult, bail};
use crate::engine::Engine;
use crate::foundations::{
    Cast, Content, Label, Packed, StyleChain, Synthesize, cast, elem,
};
use crate::introspection::Locatable;
use crate::text::{Lang, Region, TextElem};

/// Cite a work from the bibliography.
#[elem(Locatable, Synthesize)]
pub struct CiteElem {
    /// The citation key that identifies the entry in the bibliography.
    #[required]
    pub key: Label,

    /// A supplement for the citation.
    pub supplement: Option<Content>,

    /// The kind of citation to produce.
    #[default(Some(CitationForm::Normal))]
    pub form: Option<CitationForm>,

    /// The text language setting where the citation is.
    #[internal]
    #[synthesized]
    pub lang: Lang,

    /// The text region setting where the citation is.
    #[internal]
    #[synthesized]
    pub region: Option<Region>,
}

impl Synthesize for Packed<CiteElem> {
    fn synthesize(&mut self, _: &mut Engine, styles: StyleChain) -> SourceResult<()> {
        let elem = self.as_mut();
        elem.lang = Some(styles.get(TextElem::lang));
        elem.region = Some(styles.get(TextElem::region));
        Ok(())
    }
}

cast! {
    CiteElem,
    v: Content => v.unpack::<Self>().map_err(|_| "expected citation")?,
}

/// The form of the citation.
#[derive(Debug, Default, Copy, Clone, Eq, PartialEq, Hash, Cast)]
pub enum CitationForm {
    /// Display in the standard way for the active style.
    #[default]
    Normal,
    /// Produces a citation that is suitable for inclusion in a sentence.
    Prose,
    /// Mimics a bibliography entry, with full information about the cited work.
    Full,
    /// Shows only the cited work's author(s).
    Author,
    /// Shows only the cited work's year.
    Year,
}

/// A group of consecutive citations.
#[elem(Locatable)]
pub struct CiteGroup {
    /// Holds citations and potentially spaces in between them.
    #[required]
    pub children: Vec<Content>,
}

impl Packed<CiteGroup> {
    pub fn realize(&self, _engine: &mut Engine) -> SourceResult<Content> {
        bail!(self.span(), "citations are not supported in this build")
    }
}
