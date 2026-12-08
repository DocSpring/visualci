//! The server's own one-message pages (signing in, setting up the GitHub App, the waitlist, a host's 404): a card on
//! the app's background with the VisualCI mark, a title, a line of text and the way on. Self-contained (no stylesheet
//! or script to fetch) and in the app's look: its tokens, mark, buttons and light and dark themes, copied from
//! frontend/src/styles/ and Logo.tsx. Geist comes from frontend/public/fonts (the app host serves it; on the
//! other hosts' 404 the system font stands in).

/// One page. Build it with [`Panel::new`] and the setters, then [`Panel::render`].
#[derive(Debug, Default)]
pub struct Panel<'a> {
    title: &'a str,
    message: Option<&'a str>,
    /// Shown as the heading when it differs from the tab's title (the tab says "Sign in · VisualCI").
    heading: Option<&'a str>,
    refresh: Option<u32>,
    busy: bool,
    actions: Vec<(&'a str, &'a str)>,
}

impl<'a> Panel<'a> {
    #[must_use]
    pub fn new(title: &'a str) -> Self {
        Self { title, ..Self::default() }
    }

    /// The line under the title.
    #[must_use]
    pub fn message(mut self, message: &'a str) -> Self {
        self.message = Some(message);
        self
    }

    /// A heading other than the title.
    #[must_use]
    pub fn heading(mut self, heading: &'a str) -> Self {
        self.heading = Some(heading);
        self
    }

    /// Loads itself again after `seconds`, with an activity bar: something is under way.
    #[must_use]
    pub fn waiting(mut self, seconds: u32) -> Self {
        self.refresh = Some(seconds);
        self.busy = true;
        self
    }

    /// A link, shown as a button: the first is the primary one.
    #[must_use]
    pub fn action(mut self, href: &'a str, label: &'a str) -> Self {
        self.actions.push((href, label));
        self
    }

    /// The whole HTML document.
    #[must_use]
    pub fn render(&self) -> String {
        let refresh = self.refresh.map_or(String::new(), |s| format!("<meta http-equiv=\"refresh\" content=\"{s}\">"));
        let message = self.message.map_or(String::new(), |m| format!("<p>{}</p>", esc(m)));
        // No script: the app's Content-Security-Policy allows only its own. One sweep takes a second, the time a
        // waiting page takes to load itself again, so each load shows one whole sweep
        let busy = if self.busy {
            "<div class=\"bar\" role=\"progressbar\" aria-label=\"Working\"><span></span></div>"
        } else {
            ""
        };
        let actions: String = self
            .actions
            .iter()
            .enumerate()
            .map(|(i, (href, label))| {
                let class = if i == 0 { "btn btn-primary" } else { "btn" };
                format!("<a class=\"{class}\" href=\"{}\">{}</a>", esc(href), esc(label))
            })
            .collect();
        let actions = if actions.is_empty() { String::new() } else { format!("<nav>{actions}</nav>") };
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
             content=\"width=device-width, initial-scale=1\"><meta name=\"color-scheme\" content=\"light dark\">\
             {refresh}<title>{title} · VisualCI</title><style>{STYLE}</style></head><body><main{aria}>{MARK}\
             <h1>{heading}</h1>{message}{busy}{actions}</main></body></html>",
            title = esc(self.title),
            heading = esc(self.heading.unwrap_or(self.title)),
            aria = if self.busy { " aria-busy=\"true\"" } else { "" },
        )
    }

    /// The page as a response.
    pub fn response(&self) -> laravel::http::Response {
        laravel::http::Response::new(laravel::view::Html::raw(self.render()))
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The mark from Logo.tsx: two offset pages, base and head.
const MARK: &str = "<svg class=\"mark\" width=\"28\" height=\"28\" viewBox=\"0 0 20 20\" aria-hidden=\"true\"><rect \
                    x=\"2.5\" y=\"1.5\" width=\"10\" height=\"13\" rx=\"1.5\" fill=\"none\" stroke=\"currentColor\" \
                    stroke-width=\"1.6\"/><rect x=\"7.5\" y=\"5.5\" width=\"10\" height=\"13\" rx=\"1.5\" \
                    class=\"mark-head\" stroke-width=\"1.6\"/></svg>";

/// The app's tokens (frontend/src/styles/tokens.css) that these pages use, light and dark, and the card.
const STYLE: &str = "\
/* Hallmark · component: panel · genre: modern-minimal · theme: Cobalt (the app's) */
@font-face{font-family:'Geist Variable';font-style:normal;font-weight:100 900;font-display:swap;\
src:url(/fonts/geist-latin-wght-normal.woff2) format('woff2-variations')}\
:root{--font-sans:'Geist Variable',ui-sans-serif,system-ui,-apple-system,'Segoe UI',sans-serif;\
--text-sm:0.8125rem;--text-base:0.875rem;--text-lg:1.125rem;\
--space-2:8px;--space-3:12px;--space-4:16px;--space-6:24px;--space-8:32px;\
--radius:6px;--radius-lg:10px;--ease-out:cubic-bezier(0.16,1,0.3,1);--ease-in-out:cubic-bezier(0.65,0,0.35,1);\
--dur-fast:120ms;\
--color-paper:oklch(98.4% 0.003 255);--color-surface:oklch(99.6% 0.0015 255);--color-sunken:oklch(96.1% 0.005 255);\
--color-hover:oklch(95.2% 0.006 255);--color-rule:oklch(91.5% 0.006 255);--color-rule-strong:oklch(84% 0.009 255);\
--color-ink:oklch(22% 0.016 262);--color-muted:oklch(50% 0.014 262);--color-accent:oklch(51% 0.2 264);\
--color-accent-ink:oklch(98.5% 0.01 264);--color-button:oklch(51% 0.2 264);--color-button-hover:oklch(45% 0.2 264);\
--color-focus:oklch(56% 0.21 264);--shadow-sm:0 1px 2px oklch(30% 0.02 262 / 0.06);color-scheme:light}\
@media (prefers-color-scheme:dark){:root{--color-paper:oklch(16.5% 0.01 262);--color-surface:oklch(19.5% 0.012 262);\
--color-sunken:oklch(14.5% 0.009 262);--color-hover:oklch(23% 0.014 262);--color-rule:oklch(27% 0.014 262);\
--color-rule-strong:oklch(35% 0.016 262);--color-ink:oklch(95% 0.006 262);--color-muted:oklch(68% 0.014 262);\
--color-accent:oklch(64% 0.17 264);--color-button:oklch(55% 0.19 264);--color-button-hover:oklch(50% 0.19 264);\
--color-focus:oklch(70% 0.17 264);--shadow-sm:0 1px 2px oklch(0% 0 0 / 0.3);color-scheme:dark}}\
*{box-sizing:border-box}html,body{overflow-x:clip}\
body{margin:0;min-height:100dvh;display:grid;place-items:center;padding:var(--space-4);font:400 var(--text-base)/1.55 \
var(--font-sans);color:var(--color-ink);background:var(--color-paper);-webkit-font-smoothing:antialiased}\
main{width:min(100%,24rem);padding:var(--space-8);background:var(--color-surface);border:1px solid var(--color-rule);\
border-radius:var(--radius-lg);box-shadow:var(--shadow-sm)}\
.mark{display:block;color:var(--color-ink);margin-bottom:var(--space-6)}\
.mark-head{fill:var(--color-accent);stroke:var(--color-accent)}\
h1{margin:0;font-size:var(--text-lg);font-weight:600;letter-spacing:-0.01em;line-height:1.35;overflow-wrap:anywhere}\
p{margin:var(--space-2) 0 0;color:var(--color-muted);overflow-wrap:anywhere}\
.bar{position:relative;height:3px;margin-top:var(--space-6);border-radius:3px;background:var(--color-sunken);\
overflow:hidden}\
.bar span{position:absolute;inset:0 auto 0 0;width:40%;border-radius:inherit;background:var(--color-accent);\
transform:translateX(-100%);animation:sweep 1000ms var(--ease-in-out) infinite}\
@keyframes sweep{to{transform:translateX(250%)}}\
@media (prefers-reduced-motion:reduce){.bar span{animation:none;transform:none;width:100%;opacity:0.35}}\
nav{display:flex;flex-wrap:wrap;gap:var(--space-2);margin-top:var(--space-6)}\
.btn{display:inline-flex;align-items:center;justify-content:center;height:34px;padding:0 var(--space-4);\
border-radius:var(--radius);border:1px solid var(--color-rule-strong);background:var(--color-surface);\
color:var(--color-ink);font:inherit;font-weight:500;white-space:nowrap;text-decoration:none;\
transition:background-color var(--dur-fast) var(--ease-out),border-color var(--dur-fast) var(--ease-out),\
transform var(--dur-fast) var(--ease-out)}\
.btn:hover{background:var(--color-hover)}.btn:active{transform:translateY(1px)}\
.btn:focus-visible{outline:2px solid var(--color-focus);outline-offset:2px}\
.btn-primary{background:var(--color-button);border-color:var(--color-button);color:var(--color-accent-ink)}\
.btn-primary:hover{background:var(--color-button-hover);border-color:var(--color-button-hover)}\
@media (max-width:480px){main{padding:var(--space-6)}}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_escapes_its_text_and_links() {
        let html = Panel::new("A <b>&").message("x\"y").action("/a?b=1&c=\"2\"", "Go").render();
        assert!(html.contains("<h1>A &lt;b&gt;&amp;</h1>"));
        assert!(html.contains("<p>x&quot;y</p>"));
        assert!(html.contains("href=\"/a?b=1&amp;c=&quot;2&quot;\""));
        assert!(html.contains("class=\"btn btn-primary\""));
        assert!(!html.contains("http-equiv"), "no refresh unless waiting");
        assert!(!html.contains("progressbar"));
    }

    #[test]
    fn a_waiting_page_reloads_and_shows_activity() {
        let html = Panel::new("Finding").waiting(1).render();
        assert!(html.contains("<meta http-equiv=\"refresh\" content=\"1\">"));
        assert!(html.contains("role=\"progressbar\""));
        assert!(html.contains("aria-busy=\"true\""));
        assert!(!html.contains("<nav>"), "no buttons when none are given");
    }
}
