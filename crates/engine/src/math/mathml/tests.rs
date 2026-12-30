use super::*;
use crate::math::{Node, command_atom, parse};

fn latex(body: &str) -> Result<String, String> {
    to_latex(&format!("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">{body}</math>"))
}

#[test]
fn each_supported_element_maps_to_its_construct() {
    for (body, want) in [
        ("<mi>x</mi><mo>=</mo><mn>2.5</mn>", "x=2.5"),
        ("<mfrac><mi>a</mi><mi>b</mi></mfrac>", r"\frac{a}{b}"),
        ("<msqrt><mi>x</mi><mo>+</mo><mn>1</mn></msqrt>", r"\sqrt{x+1}"),
        ("<mroot><mi>x</mi><mn>3</mn></mroot>", r"\sqrt[3]{x}"),
        ("<msub><mi>x</mi><mi>i</mi></msub>", "x_{i}"),
        ("<msup><mi>x</mi><mn>2</mn></msup>", "x^{2}"),
        ("<msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup>", "x_{i}^{2}"),
        ("<msup><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow><mn>2</mn></msup>", "{a+b}^{2}"),
        ("<munderover><mo>∑</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi></munderover><mi>i</mi>", r"\sum_{i=1}^{n}i"),
        ("<munder><mi>lim</mi><mrow><mi>x</mi><mo>→</mo><mi>∞</mi></mrow></munder>", r"\lim\limits_{x\to\infty}"),
        ("<mover><mo>∏</mo><mi>n</mi></mover>", r"\prod^{n}"),
        ("<msubsup><mo>∫</mo><mn>0</mn><mn>1</mn></msubsup><mi>x</mi>", r"\int\nolimits_{0}^{1}x"),
        ("<mfenced><mi>a</mi><mi>b</mi></mfenced>", r"\left(a,b\right)"),
        ("<mfenced open='[' close='' separators=''><mi>a</mi><mi>b</mi></mfenced>", r"\left[ab\right."),
        (
            "<mtable><mtr><mtd><mi>a</mi></mtd><mtd><mi>b</mi></mtd></mtr><mtr><mtd><mn>0</mn></mtd><mtd/></mtr></mtable>",
            r"\begin{matrix}a&b\\0&{}\end{matrix}",
        ),
        ("<mi>α</mi><mi>x</mi>", r"\alpha x"),
        ("<mi>sin</mi><mo>\u{2061}</mo><mi>x</mi>", r"\sin x"),
        ("<mi mathvariant='normal'>d</mi><mi>x</mi>", r"\mathrm{d}x"),
        ("<mi>a</mi><mo>−</mo><mi>b</mi><mo>≤</mo><mo>{</mo>", r"a-b\le\{"),
        ("<mn>1,5</mn>", "1{,}5"),
        ("<mn>1 000</mn>", "1000"),
        ("<mn>1</mn><msup><mn>2</mn><mi>n</mi></msup>", "1 2^{n}"),
        ("<mtext>if x</mtext>", r"\text{if x}"),
        ("<semantics><mi>x</mi><annotation encoding='application/x-tex'>y</annotation></semantics>", "x"),
    ] {
        assert_eq!(latex(body).as_deref(), Ok(want), "{body}");
    }
}

/// `(` … `)` as operators stretch in MathML, so around something tall they become a fence.
#[test]
fn operators_around_tall_content_become_fences() {
    let frac = "<mfrac><mi>a</mi><mi>b</mi></mfrac>";
    let table = "<mtable><mtr><mtd><mi>a</mi></mtd></mtr></mtable>";
    for (body, want) in [
        (format!("<mo>(</mo>{frac}<mo>)</mo>"), r"\left(\frac{a}{b}\right)"),
        ("<mo>(</mo><mi>a</mi><mo>)</mo>".into(), "(a)"),
        (format!("<mo stretchy='false'>(</mo>{frac}<mo stretchy='false'>)</mo>"), r"(\frac{a}{b})"),
        // The first bracket closes before the row ends.
        (format!("<mo>(</mo>{frac}<mo>)</mo><mo>(</mo><mi>c</mi><mo>)</mo>"), r"(\frac{a}{b})(c)"),
        (format!("<mo>{{</mo>{table}"), r"\left\{\begin{matrix}a\end{matrix}\right."),
    ] {
        assert_eq!(latex(&body).as_deref(), Ok(want), "{body}");
    }
}

/// What can't be carried over is an error naming it, never an equation with a part missing.
#[test]
fn what_is_outside_the_subset_is_refused() {
    for (body, named) in [
        ("<menclose notation='box'><mi>x</mi></menclose>", "menclose"),
        ("<mi>x</mi><mspace width='2em'/>", "mspace"),
        ("<mover accent='true'><mi>x</mi><mo>^</mo></mover>", "mover"),
        ("<mfrac linethickness='0'><mi>n</mi><mi>k</mi></mfrac>", "mfrac"),
        ("<mfrac><mi>n</mi></mfrac>", "mfrac"),
        ("<mi mathvariant='double-struck'>R</mi>", "double-struck"),
        ("<mtable><mlabeledtr><mtd/><mtd/></mlabeledtr></mtable>", "mlabeledtr"),
        ("<mtable><mtr><mtd columnspan='2'><mi>x</mi></mtd></mtr></mtable>", "columnspan"),
        ("<mtext>a}b</mtext>", "mtext"),
        ("<mi>\u{E123}</mi>", "U+E123"),
        ("stray <mi>x</mi>", "text"),
        ("", "empty"),
    ] {
        let err = latex(body).expect_err(body);
        assert!(err.contains(named), "{body}: {err}");
    }
    assert!(to_latex("<mrow><mi>x</mi></mrow>").is_err(), "no math element");
    assert!(to_latex("<math><mi>x</math>").is_err(), "not well-formed");
    assert!(to_latex("<math><mi>x</mi><mo>&nosuch;</mo></math>").is_err(), "an unknown entity");
    assert!(to_latex("<math><mi>x</mi></math> or <math><mi>y</mi></math>").is_err(), "two equations");
}

#[test]
fn hostile_nesting_is_refused_without_overflowing() {
    for n in [100, 5000] {
        for (open, close) in [("<mrow>", "</mrow>"), ("<msqrt>", "</msqrt>")] {
            assert!(latex(&format!("{}<mi>x</mi>{}", open.repeat(n), close.repeat(n))).is_err(), "{open} {n}");
        }
    }
    // At the deepest nesting accepted, the typesetter still draws the innermost content.
    let deepest =
        (1..200).rev().find_map(|n| latex(&format!("{}<mi>x</mi>{}", "<msqrt><mfenced>".repeat(n), "</mfenced></msqrt>".repeat(n))).ok()).unwrap();
    let (svg, _) = crate::math::to_svg(&deepest, 12.0);
    assert!(String::from_utf8(svg).unwrap().contains(">x</text>"));
}

/// Zero in any spelling is no bar, which the typesetter can't leave out; a thin bar is still a bar.
#[test]
fn only_a_zero_thickness_takes_the_bar_away() {
    let fraction = |t: &str| latex(&format!("<mfrac linethickness='{t}'><mi>n</mi><mi>k</mi></mfrac>"));
    for zero in ["0", "0pt", " 0.0em", ".0", "0%"] {
        assert!(fraction(zero).is_err(), "{zero}");
    }
    for bar in ["0.5pt", ".5", "01pt", "1", "thin", "medium"] {
        assert_eq!(fraction(bar).as_deref(), Ok(r"\frac{n}{k}"), "{bar}");
    }
}

/// An empty last row still takes its line.
#[test]
fn empty_table_rows_are_kept() {
    let height = |rows: &str| {
        let tex = latex(&format!("<mtable><mtr><mtd><mi>a</mi></mtd></mtr>{rows}</mtable>")).unwrap();
        crate::math::to_svg(&tex, 12.0).1.1
    };
    for empty in ["<mtr><mtd/></mtr>", "<mtr/>", "<mtr><mtd><mrow/></mtd></mtr>"] {
        assert_eq!(height(empty), height("<mtr><mtd><mi>b</mi></mtd></mtr>"), "{empty}");
    }
}

/// Scripts (`msubsup`) go beside their base and limits (`munderover`) above and below it, whatever
/// the base is; limits make it taller and no wider than the widest of them.
#[test]
fn scripts_and_limits_go_where_the_element_puts_them() {
    for base in ["<mo>∫</mo>", "<mo>∑</mo>", "<mi>lim</mi>", "<mrow><mi>max</mi></mrow>"] {
        let size = |element: &str| {
            let tex = latex(&format!("<{element}>{base}<mn>0</mn><mn>1</mn></{element}>")).unwrap();
            // Inside a fence too, whose content the parser reads one atom at a time.
            let fenced = crate::math::to_svg(&format!(r"\left.{tex}\right."), 12.0).1;
            let (w, h) = crate::math::to_svg(&tex, 12.0).1;
            assert!((fenced.1 - h).abs() < 1e-6, "{tex}");
            (w, h)
        };
        let (beside, stacked) = (size("msubsup"), size("munderover"));
        assert!(beside.0 > stacked.0 && beside.1 < stacked.1, "{base}: {beside:?} {stacked:?}");
    }
}

/// Every command the converter can write is one the typesetter knows: an unknown one would be
/// drawn as its own name.
#[test]
fn every_written_command_is_known_to_the_typesetter() {
    for c in ('\u{A1}'..='\u{2FFF}').filter(|c| !c.is_whitespace()) {
        let Ok(tex) = latex(&format!("<mo>{c}</mo>")) else { continue };
        if let Some(name) = tex.strip_prefix('\\') {
            assert!(!matches!(command_atom(name), Node::Text(_)), "{c}: {tex}");
        }
    }
    assert_eq!(parse(r"\sin"), Node::Group(vec![Node::Text("sin".into())]));
}
