// VisualCI's PDFBox rasterizer: `pdfbox render` (PDFBox's PDFToImage tool) with the same options and the same drawing,
// plus three things that tool doesn't do (sc-10019):
//
// - A form whose fields' appearances can't be refreshed (a field's default appearance, /DA, missing, not a string, or
//   naming a font the form doesn't have) is still drawn. PDFToImage calls PDAcroForm.refreshAppearances() unguarded,
//   and its first bad field throws (`/DA is a required entry`), failing the whole document. Here a failed refresh is
//   done again field by field. A field that fails gets Helv (in the form's default resources: PDFBox's AcroForm fixup
//   puts it there) in place of its font, keeping the size and colour its /DA gives, then the plain fallback
//   `/Helv 0 Tf 0 g`, and a field that still fails keeps the appearance stream it has, or shows nothing.
// - A page asking for more than FORM_BUDGET form XObject draws is drawn with the forms past the budget left out, and a
//   warning saying so, rather than running into the renderer's timeout (sc-10424).
// - A page that can't be drawn comes out blank, at the size PDFBox would have drawn it, and the other pages are drawn.
// - Failures are classified by exit code, so the renderer retries only what another attempt could fix: 4 for a PDF
//   that can't be read (the same on every attempt), 3 for running out of memory, 5 for failing to write a page's PNG
//   (a full disk, an unwritable directory), 6 for an encrypted PDF it can't open without a password it doesn't have
//   (a user password, or certificate encryption; sc-10424). Anything else (an unexpected crash, a kill) the renderer
//   treats as transient. A PDF with only an owner password opens with the empty user password, as in any viewer, and
//   draws.
//
// Each warning (a form drawn with the fallback, a blank page) goes to stdout as one line starting `visualci-warning: `,
// which the renderer reports with the render. A document whose form refreshes cleanly and whose pages all draw takes
// exactly PDFToImage's path, so its pixels don't move. Usage, as `pdfbox render`:
// -format png -dpi N -quality Q -outputPrefix PREFIX --input FILE

import java.awt.image.BufferedImage;
import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

import org.apache.pdfbox.Loader;
import org.apache.pdfbox.cos.COSBase;
import org.apache.pdfbox.cos.COSDictionary;
import org.apache.pdfbox.cos.COSName;
import org.apache.pdfbox.cos.COSString;
import org.apache.pdfbox.pdmodel.PDDocument;
import org.apache.pdfbox.pdmodel.PDPage;
import org.apache.pdfbox.pdmodel.common.PDRectangle;
import org.apache.pdfbox.pdmodel.encryption.InvalidPasswordException;
import org.apache.pdfbox.pdmodel.graphics.form.PDFormXObject;
import org.apache.pdfbox.pdmodel.graphics.form.PDTransparencyGroup;
import org.apache.pdfbox.pdmodel.interactive.annotation.PDAnnotationWidget;
import org.apache.pdfbox.pdmodel.interactive.form.PDAcroForm;
import org.apache.pdfbox.pdmodel.interactive.form.PDField;
import org.apache.pdfbox.pdmodel.interactive.form.PDTerminalField;
import org.apache.pdfbox.rendering.ImageType;
import org.apache.pdfbox.rendering.PDFRenderer;
import org.apache.pdfbox.rendering.PageDrawer;
import org.apache.pdfbox.rendering.PageDrawerParameters;
import org.apache.pdfbox.tools.imageio.ImageIOUtil;

public final class VisualciRender {
    static final int OUT_OF_MEMORY = 3;
    static final int UNREADABLE = 4;
    static final int OUTPUT_FAILED = 5;
    static final int ENCRYPTED = 6;

    /// Form XObject draws on one page, at most. A form is drawn once for every path to it through the forms that draw
    /// it, so forms shared across a few levels of nesting can ask for millions of draws from a small file: OpenPDF's
    /// nested form XObject stress test (8 levels of 8 shared forms, 8^8 draws) ran past the 300 s timeout (sc-10424).
    /// PDFBox takes about 1.5 ms a form draw there (each clips to its bounding box), so 20,000 is about 30 s: real pages
    /// draw far fewer.
    static final int FORM_BUDGET = 20_000;

    /// PDFRenderer whose pages stop drawing form XObjects past FORM_BUDGET; `skipped` counts the ones the last page left
    /// out. A form left out isn't opened, so the forms inside it cost nothing.
    static final class BudgetedRenderer extends PDFRenderer {
        long skipped;

        BudgetedRenderer(PDDocument document) {
            super(document);
        }

        @Override
        protected PageDrawer createPageDrawer(PageDrawerParameters parameters) throws IOException {
            skipped = 0;
            return new PageDrawer(parameters) {
                int drawn;

                boolean spend() {
                    if (drawn >= FORM_BUDGET) {
                        skipped++;
                        return false;
                    }
                    drawn++;
                    return true;
                }

                @Override
                public void showForm(PDFormXObject form) throws IOException {
                    if (spend()) {
                        super.showForm(form);
                    }
                }

                @Override
                public void showTransparencyGroup(PDTransparencyGroup group) throws IOException {
                    if (spend()) {
                        super.showTransparencyGroup(group);
                    }
                }
            };
        }
    }
    static final String FALLBACK_DA = "/Helv 0 Tf 0 g";

    /// Writing a page's PNG failed: a full disk or an unwritable directory, not the PDF.
    static final class OutputFailure extends Exception {
        private static final long serialVersionUID = 1L;

        OutputFailure(String message, Throwable cause) {
            super(message, cause);
        }
    }

    public static void main(String[] args) {
        // As PDFBox's CLI does.
        System.setProperty("apple.awt.UIElement", "true");
        String format = "jpg";
        String prefix = null;
        String input = null;
        int dpi = 96;
        float quality = -1;
        for (int i = 0; i < args.length; i++) {
            String value = i + 1 < args.length ? args[i + 1] : null;
            switch (args[i]) {
                case "-format" -> { format = value; i++; }
                case "-dpi", "-resolution" -> { dpi = Integer.parseInt(value); i++; }
                case "-quality" -> { quality = Float.parseFloat(value); i++; }
                case "-prefix", "-outputPrefix" -> { prefix = value; i++; }
                case "-i", "--input" -> { input = value; i++; }
                default -> {
                    System.err.println("visualci-render: unknown option " + args[i]);
                    System.exit(2);
                }
            }
        }
        if (input == null || prefix == null || format == null) {
            System.err.println("visualci-render: -outputPrefix and --input are required");
            System.exit(2);
        }
        if (quality < 0) {
            quality = "png".equals(format) ? 0f : 1f;
        }
        int code = 0;
        try {
            render(new File(input), prefix, format, dpi, quality);
        } catch (OutputFailure e) {
            System.err.println("visualci-error: " + e.getMessage());
            e.printStackTrace();
            code = OUTPUT_FAILED;
        } catch (IOException | RuntimeException | Error e) {
            if (outOfMemory(e)) {
                System.err.println("visualci-error: out of memory drawing the PDF");
                code = OUT_OF_MEMORY;
            } else if (mentions(e, "no space left on device")) {
                System.err.println("visualci-error: " + describe(e));
                code = OUTPUT_FAILED;
            } else if (encrypted(e)) {
                System.err.println("visualci-error: encrypted: " + describe(e));
                code = ENCRYPTED;
            } else if (e instanceof Error && !(e instanceof StackOverflowError)) {
                // Not the PDF's doing as far as we know (a JVM failure): let the renderer try again.
                System.err.println("visualci-error: " + describe(e));
                e.printStackTrace();
                code = 1;
            } else {
                System.err.println("visualci-error: " + describe(e));
                e.printStackTrace();
                code = UNREADABLE;
            }
        }
        System.exit(code);
    }

    static void render(File input, String prefix, String format, int dpi, float quality)
            throws IOException, OutputFailure {
        try (PDDocument document = Loader.loadPDF(input)) {
            for (String warning : refreshForm(document)) {
                warn(warning);
            }
            BudgetedRenderer renderer = new BudgetedRenderer(document);
            renderer.setSubsamplingAllowed(false);
            int pages = document.getNumberOfPages();
            if (pages == 0) {
                // A page tree with no pages (FOP writes one for a document it couldn't fill): there's nothing to draw,
                // and the same file never will have. Failing as unreadable makes it permanent, not retried.
                throw new IOException("the PDF has no pages");
            }
            List<String> blank = new ArrayList<>();
            Throwable firstFailure = null;
            for (int i = 0; i < pages; i++) {
                BufferedImage image;
                try {
                    image = renderer.renderImageWithDPI(i, dpi, ImageType.RGB);
                    if (renderer.skipped > 0) {
                        warn(String.format(Locale.ROOT, "page %d: drawn without %,d of its form XObject draws: past the "
                                + "%,d a page may ask for (forms shared across levels of nesting are drawn once per path "
                                + "to them)", i + 1, renderer.skipped, FORM_BUDGET));
                    }
                } catch (IOException | RuntimeException | StackOverflowError e) {
                    if (outOfMemory(e)) {
                        throw new OutOfMemoryError(describe(e));
                    }
                    if (firstFailure == null) {
                        firstFailure = e;
                    }
                    image = blankPage(document.getPage(i), dpi);
                    blank.add("page " + (i + 1) + " couldn't be drawn: " + describe(e));
                }
                write(image, prefix + "-" + (i + 1) + "." + format, dpi, quality);
            }
            if (pages > 0 && blank.size() == pages) {
                // Nothing drew: a document of blank pages would pass as drawn. It's the PDF's own failure.
                throw new IOException("no page could be drawn: " + describe(firstFailure), firstFailure);
            }
            blank.forEach(VisualciRender::warn);
        }
    }

    static void warn(String warning) {
        System.out.println("visualci-warning: " + warning);
    }

    static void write(BufferedImage image, String name, int dpi, float quality) throws OutputFailure {
        boolean written;
        try {
            written = ImageIOUtil.writeImage(image, name, dpi, quality);
        } catch (IOException | RuntimeException e) {
            throw new OutputFailure("couldn't write " + name + ": " + describe(e), e);
        }
        if (!written) {
            throw new IllegalStateException("no image writer for " + name);
        }
    }

    /// A white page the size PDFRenderer.renderImage would have made for this page: its crop box at the DPI, rounded
    /// down, at least a pixel, turned for a /Rotate of 90 or 270.
    static BufferedImage blankPage(PDPage page, int dpi) {
        PDRectangle crop = page.getCropBox();
        float scale = dpi / 72f;
        int width = (int) Math.max(Math.floor(crop.getWidth() * scale), 1);
        int height = (int) Math.max(Math.floor(crop.getHeight() * scale), 1);
        int rotation = page.getRotation();
        if (rotation == 90 || rotation == 270) {
            int swap = width;
            width = height;
            height = swap;
        }
        BufferedImage image = new BufferedImage(width, height, BufferedImage.TYPE_INT_RGB);
        java.awt.Graphics2D g = image.createGraphics();
        g.setColor(java.awt.Color.WHITE);
        g.fillRect(0, 0, width, height);
        g.dispose();
        return image;
    }

    /// Whether this failure is running out of memory: an OutOfMemoryError anywhere in its causes, or a message saying
    /// so (some decoders catch the error and throw their own).
    static boolean outOfMemory(Throwable e) {
        int depth = 0;
        for (Throwable c = e; c != null && depth++ < 32; c = c.getCause()) {
            if (c instanceof OutOfMemoryError) {
                return true;
            }
        }
        return mentions(e, "out of memory") || mentions(e, "no more memory");
    }

    /// Whether this failure is PDFBox refusing an encrypted PDF it can't open: a user password other than the empty one
    /// (InvalidPasswordException), or certificate encryption (/Adobe.PubSec), which needs a private key ("Provided
    /// decryption material is not compatible with the document").
    static boolean encrypted(Throwable e) {
        int depth = 0;
        for (Throwable c = e; c != null && depth++ < 32; c = c.getCause()) {
            if (c instanceof InvalidPasswordException) {
                return true;
            }
        }
        return mentions(e, "decryption material");
    }

    /// Whether the message of this failure or one of its causes contains the text, ignoring case.
    static boolean mentions(Throwable e, String text) {
        int depth = 0;
        for (Throwable c = e; c != null && depth++ < 32; c = c.getCause()) {
            if (c.getMessage() != null && c.getMessage().toLowerCase(Locale.ROOT).contains(text)) {
                return true;
            }
        }
        return false;
    }

    /// Refresh the form's appearances as PDFToImage does, and where that fails, field by field with the fallback.
    /// Returns the warnings to report: one for each distinct reason fields needed the fallback or kept their
    /// appearance.
    static List<String> refreshForm(PDDocument document) {
        List<String> warnings = new ArrayList<>();
        PDAcroForm form;
        try {
            // With PDFBox's default fixup, as PDFToImage: it gives the form a /DA and Helv in its resources when it
            // has none, and tries a refresh itself, quietly, when the form asks for one.
            form = document.getDocumentCatalog().getAcroForm();
            if (form == null || !form.getNeedAppearances()) {
                return warnings;
            }
        } catch (RuntimeException e) {
            warnings.add("form fields drawn without refreshing their appearance: " + describe(e));
            return warnings;
        }
        Exception first;
        try {
            form.refreshAppearances();
            return warnings;
        } catch (IOException | RuntimeException e) {
            first = e;
        }
        try {
            if (form.getDefaultAppearance().isEmpty()) {
                form.setDefaultAppearance(FALLBACK_DA);
            }
            // Reason -> number of fields, in the order first seen.
            Map<String, Integer> fallback = new LinkedHashMap<>();
            Map<String, Integer> skipped = new LinkedHashMap<>();
            for (PDField field : form.getFieldTree()) {
                if (!(field instanceof PDTerminalField terminal)) {
                    continue;
                }
                String reason;
                try {
                    form.refreshAppearances(List.of(field));
                    continue;
                } catch (IOException | RuntimeException e) {
                    reason = describe(e);
                }
                if (refreshWithFallback(form, terminal)) {
                    fallback.merge(reason, 1, Integer::sum);
                } else {
                    skipped.merge(reason, 1, Integer::sum);
                }
            }
            fallback.forEach((reason, n) ->
                    warnings.add(count(n) + " drawn with a fallback font (Helvetica): " + reason));
            skipped.forEach((reason, n) ->
                    warnings.add(count(n) + " drawn without refreshing their appearance: " + reason));
            if (warnings.isEmpty()) {
                // The refresh failed as a whole but every field refreshed on its own.
                warnings.add("form fields refreshed one by one after the form's refresh failed: " + describe(first));
            }
        } catch (RuntimeException e) {
            // The form's field tree itself can't be walked: fields keep the appearance streams they have.
            warnings.add("form fields drawn without refreshing their appearance: " + describe(first));
        }
        return warnings;
    }

    /// Refresh a field that failed: first with Helv in place of the font each /DA names (keeping its size and
    /// colour), then with the plain fallback /DA. Whether either worked.
    static boolean refreshWithFallback(PDAcroForm form, PDTerminalField field) {
        for (boolean keepSizeAndColour : new boolean[] {true, false}) {
            setFallbackAppearance(form, field, keepSizeAndColour);
            try {
                form.refreshAppearances(List.of(field));
                return true;
            } catch (IOException | RuntimeException e) {
                // Next fallback, or give up.
            }
        }
        return false;
    }

    /// Give the field, and each of its widgets that has one of its own, a fallback /DA: its own /DA (the field's
    /// inherited from its parents or the form) with Helv as the font, or the plain fallback.
    static void setFallbackAppearance(PDAcroForm form, PDTerminalField field, boolean keepSizeAndColour) {
        COSDictionary own = field.getCOSObject();
        COSBase inherited = inheritedDA(own);
        if (inherited == null) {
            inherited = new COSString(form.getDefaultAppearance());
        }
        own.setItem(COSName.DA, new COSString(keepSizeAndColour ? withFallbackFont(inherited) : FALLBACK_DA));
        for (PDAnnotationWidget widget : field.getWidgets()) {
            COSDictionary dict = widget.getCOSObject();
            if (dict != own && dict.containsKey(COSName.DA)) {
                String da = keepSizeAndColour ? withFallbackFont(dict.getDictionaryObject(COSName.DA)) : FALLBACK_DA;
                dict.setItem(COSName.DA, new COSString(da));
            }
        }
    }

    /// The field's /DA, or the nearest parent's.
    static COSBase inheritedDA(COSDictionary field) {
        COSDictionary dict = field;
        for (int depth = 0; dict != null && depth < 64; depth++) {
            COSBase da = dict.getDictionaryObject(COSName.DA);
            if (da != null) {
                return da;
            }
            dict = dict.getCOSDictionary(COSName.PARENT);
        }
        return null;
    }

    /// A /DA string with Helv as the font of its last `Tf`, the rest (size, colour) as it was: `/Helvetica 14 Tf 0 0 1
    /// rg` gives `/Helv 14 Tf 0 0 1 rg`. The plain fallback when the /DA isn't a string or has no `/Font size Tf`.
    static String withFallbackFont(COSBase da) {
        if (!(da instanceof COSString string)) {
            return FALLBACK_DA;
        }
        String[] tokens = string.getString().trim().split("\\s+");
        for (int i = tokens.length - 1; i >= 2; i--) {
            if (tokens[i].equals("Tf") && tokens[i - 2].startsWith("/")) {
                tokens[i - 2] = "/Helv";
                return String.join(" ", tokens);
            }
        }
        return FALLBACK_DA;
    }

    static String count(int n) {
        return n == 1 ? "1 form field" : n + " form fields";
    }

    /// A reason a person can read, for the common causes; the exception's own message otherwise.
    static String describe(Throwable e) {
        String message = e.getMessage() == null ? "" : e.getMessage();
        if (message.contains("/DA is a required entry")) {
            return "missing default appearance (/DA)";
        }
        if (e instanceof ClassCastException && message.contains("COSString")) {
            return "a default appearance (/DA) that isn't a string";
        }
        int font = message.indexOf("Could not find font: ");
        if (font >= 0) {
            return "a default appearance (/DA) naming a font the form doesn't have ("
                    + message.substring(font + "Could not find font: ".length()) + ")";
        }
        if (e instanceof StackOverflowError) {
            return "the PDF's structure nests too deeply to draw (StackOverflowError)";
        }
        return message.isEmpty() ? e.getClass().getName() : e.getClass().getSimpleName() + ": " + message;
    }
}
