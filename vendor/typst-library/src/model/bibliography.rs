//! Size-trimmed stub of Typst's bibliography module for joplin-rs.
//!
//! The application only uses Typst to typeset Markdown-derived PDFs and never
//! uses bibliography/citation features, so the heavy `hayagriva`/CSL stack is
//! removed. The element definitions are kept so that references and the standard
//! library still compile.

use std::num::NonZeroUsize;

use ecow::EcoString;
use typst_syntax::Span;
use typst_utils::NonZeroExt;

use crate::diag::SourceResult;
use crate::engine::Engine;
use crate::foundations::{
    Content, Label, LocatableSelector, NativeElement, OneOrMultiple, Packed, ShowSet, Smart,
    StyleChain, Styles, Synthesize, elem,
};
use crate::introspection::Locatable;
use crate::layout::{Em, PadElem};
use crate::loading::DataSource;
use crate::model::HeadingElem;
use crate::text::{Lang, LocalName, Region, TextElem};

/// A bibliography / reference listing.
///
/// Bibliography loading is disabled in this build; the element is kept so that
/// documents using `@label` references still parse.
#[elem(Locatable, Synthesize, ShowSet, LocalName)]
pub struct BibliographyElem {
    /// One or multiple paths to or raw bytes for bibliography files.
    #[required]
    pub sources: OneOrMultiple<DataSource>,

    /// The title of the bibliography.
    pub title: Smart<Option<Content>>,

    /// Whether to include all works from the given bibliography files.
    #[default(false)]
    pub full: bool,

    /// Defines which citations to include in the bibliography.
    pub target: Smart<LocatableSelector>,

    /// Conceptually groups this bibliography with other bibliographies.
    #[default(Some(Smart::Auto))]
    pub group: Option<Smart<EcoString>>,

    /// The language setting where the bibliography is.
    #[internal]
    #[synthesized]
    pub lang: Lang,

    /// The region setting where the bibliography is.
    #[internal]
    #[synthesized]
    pub region: Option<Region>,
}

impl BibliographyElem {
    /// Whether any bibliography contains the given key.
    ///
    /// Bibliographies are unsupported in this build, so this is always false.
    pub fn has(_engine: &mut Engine, _key: Label, _span: Span) -> bool {
        false
    }
}

impl Packed<BibliographyElem> {
    /// Produces the heading for the bibliography, if any.
    pub fn realize_title(&self, styles: StyleChain) -> Option<Content> {
        self.title
            .get_cloned(styles)
            .unwrap_or_else(|| {
                Some(TextElem::packed(Packed::<BibliographyElem>::local_name_in(styles)))
            })
            .map(|title| {
                HeadingElem::new(title)
                    .with_depth(NonZeroUsize::ONE)
                    .pack()
                    .spanned(self.span())
            })
    }
}

impl Synthesize for Packed<BibliographyElem> {
    fn synthesize(&mut self, _: &mut Engine, styles: StyleChain) -> SourceResult<()> {
        let elem = self.as_mut();
        elem.lang = Some(styles.get(TextElem::lang));
        elem.region = Some(styles.get(TextElem::region));
        Ok(())
    }
}

impl ShowSet for Packed<BibliographyElem> {
    fn show_set(&self, _: StyleChain) -> Styles {
        const INDENT: Em = Em::new(1.0);
        let mut out = Styles::new();
        out.set(HeadingElem::numbering, None);
        out.set(PadElem::left, INDENT.into());
        out
    }
}

impl LocalName for Packed<BibliographyElem> {
    const KEY: &'static str = "bibliography";
}

/// Translation of `font-weight="light"` in CSL.
#[elem]
pub struct CslLightElem {
    #[required]
    pub body: Content,
}

/// Translation of `display="indent"` in CSL.
#[elem]
pub struct CslIndentElem {
    #[required]
    pub body: Content,
}
