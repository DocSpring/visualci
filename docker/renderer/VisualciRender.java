// VisualCI's PDFBox rasterizer: `pdfbox render` (PDFBox's PDFToImage tool) with the same options and the same drawing,
// plus two things that tool doesn't do (sc-10019):
//
// - A form whose fields' appearances can't be refreshed (a field's default appearance, /DA, missing, not a string, or
//   naming a font the form doesn't have) is still drawn. PDFToImage calls PDAcroForm.refreshAppearances() unguarded,
//   and its first bad field throws (`/DA is a required entry`), failing the whole document. Here a failed refresh is
//   done again field by field: a field that fails gets the fallback default appearance `/Helv 0 Tf 0 g` (Helv is in
//   the form's default resources: PDFBox's AcroForm fixup puts it there) and one more try, and a field that still
//   fails keeps the appearance stream it has, or shows nothing. Each such document prints a warning on stdout, one line
//   starting `visualci-warning: `, which the renderer reports with the render.
// - Failures are classified by exit code, so the renderer retries only what another attempt could fix: 4 for a PDF
//   that can't be read or drawn (the same on every attempt), 3 for running out of memory. Anything else (an unexpected
//   crash, a kill) the renderer treats as transient.
//
// A document whose form refreshes cleanly takes exactly PDFToImage's path, so its pixels don't move. Usage, as
// `pdfbox render`: -format png -dpi N -quality Q -outputPrefix PREFIX --input FILE

import java.awt.image.BufferedImage;
import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;

import org.apache.pdfbox.Loader;
import org.apache.pdfbox.cos.COSDictionary;
import org.apache.pdfbox.cos.COSName;
import org.apache.pdfbox.cos.COSString;
import org.apache.pdfbox.pdmodel.PDDocument;
import org.apache.pdfbox.pdmodel.interactive.annotation.PDAnnotationWidget;
import org.apache.pdfbox.pdmodel.interactive.form.PDAcroForm;
import org.apache.pdfbox.pdmodel.interactive.form.PDField;
import org.apache.pdfbox.pdmodel.interactive.form.PDTerminalField;
import org.apache.pdfbox.rendering.ImageType;
import org.apache.pdfbox.rendering.PDFRenderer;
import org.apache.pdfbox.tools.imageio.ImageIOUtil;

public final class VisualciRender {
    static final int UNREADABLE = 4;
    static final int OUT_OF_MEMORY = 3;
    static final String FALLBACK_DA = "/Helv 0 Tf 0 g";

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
        try {
            render(new File(input), prefix, format, dpi, quality);
        } catch (OutOfMemoryError e) {
            System.err.println("visualci-error: out of memory drawing the PDF");
            System.exit(OUT_OF_MEMORY);
        } catch (IOException | RuntimeException | StackOverflowError e) {
            System.err.println("visualci-error: " + describe(e));
            e.printStackTrace();
            System.exit(UNREADABLE);
        }
        System.exit(0);
    }

    static void render(File input, String prefix, String format, int dpi, float quality) throws IOException {
        try (PDDocument document = Loader.loadPDF(input)) {
            for (String warning : refreshForm(document)) {
                System.out.println("visualci-warning: " + warning);
            }
            PDFRenderer renderer = new PDFRenderer(document);
            renderer.setSubsamplingAllowed(false);
            for (int i = 0; i < document.getNumberOfPages(); i++) {
                BufferedImage image = renderer.renderImageWithDPI(i, dpi, ImageType.RGB);
                String name = prefix + "-" + (i + 1) + "." + format;
                if (!ImageIOUtil.writeImage(image, name, dpi, quality)) {
                    throw new IllegalStateException("no image writer for " + format);
                }
            }
        }
    }

    /// Refresh the form's appearances as PDFToImage does, and where that fails, field by field with the fallback.
    /// Returns the warnings to report.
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
            int fallback = 0;
            int skipped = 0;
            String skippedReason = null;
            for (PDField field : form.getFieldTree()) {
                if (!(field instanceof PDTerminalField terminal)) {
                    continue;
                }
                try {
                    form.refreshAppearances(List.of(field));
                    continue;
                } catch (IOException | RuntimeException e) {
                    // Try again with the fallback below.
                }
                setFallbackAppearance(terminal);
                try {
                    form.refreshAppearances(List.of(field));
                    fallback++;
                } catch (IOException | RuntimeException e) {
                    skipped++;
                    if (skippedReason == null) {
                        skippedReason = describe(e);
                    }
                }
            }
            String reason = describe(first);
            if (fallback > 0) {
                warnings.add(count(fallback) + " drawn with a fallback default appearance (Helvetica): " + reason);
            }
            if (skipped > 0) {
                warnings.add(count(skipped) + " drawn without refreshing their appearance: " + skippedReason);
            }
            if (warnings.isEmpty()) {
                // The refresh failed as a whole but every field refreshed on its own.
                warnings.add("form fields refreshed one by one after the form's refresh failed: " + reason);
            }
        } catch (RuntimeException e) {
            // The form's field tree itself can't be walked: fields keep the appearance streams they have.
            warnings.add("form fields drawn without refreshing their appearance: " + describe(first));
        }
        return warnings;
    }

    /// Give the field, and each of its widgets that has one of its own, the fallback /DA.
    static void setFallbackAppearance(PDTerminalField field) {
        field.getCOSObject().setItem(COSName.DA, new COSString(FALLBACK_DA));
        for (PDAnnotationWidget widget : field.getWidgets()) {
            COSDictionary dict = widget.getCOSObject();
            if (dict != field.getCOSObject() && dict.containsKey(COSName.DA)) {
                dict.setItem(COSName.DA, new COSString(FALLBACK_DA));
            }
        }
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
        if (message.startsWith("Could not find font")) {
            return "a default appearance (/DA) naming a font the form doesn't have (" + message + ")";
        }
        if (e instanceof StackOverflowError) {
            return "the PDF's structure nests too deeply to draw (StackOverflowError)";
        }
        return message.isEmpty() ? e.getClass().getName() : e.getClass().getSimpleName() + ": " + message;
    }
}
