const canvas = document.getElementById("editor");
const picker = document.getElementById("plan");
const loading = document.getElementById("loading");

function failure(message) {
    document.getElementById("message").textContent = message;
    loading.hidden = false;
}

async function start() {
    const { default: init, Editor } = await import("./jacaplan.js");
    // Compress explicitly so even a plain static host can serve the full editor.
    const response = await fetch("./editor.bin");
    if (!response.ok) throw new Error("Could not load the WebAssembly binary");
    const wasm = response.body.pipeThrough(new DecompressionStream("gzip"));
    await init({ module_or_path: new Response(wasm, {
        headers: { "Content-Type": "application/wasm" },
    }) });
    const editor = new Editor();
    await editor.start(canvas);

    let reading = false;
    async function open(files) {
        if (!files.length || reading) return;
        if (files.length !== 1 || !/\.jplan$/i.test(files[0].name)) {
            editor.error("Choose one .jplan file.");
            return;
        }
        const file = files[0];
        if (file.size > editor.limit()) {
            editor.error("This plan exceeds the 64 MiB file limit.");
            return;
        }
        reading = true;
        try {
            const bytes = new Uint8Array(await file.arrayBuffer());
            editor.open(file.name, bytes);
        } catch (error) {
            editor.error("Could not read this file. Check that it is available on your device.");
        } finally {
            reading = false;
            canvas.focus();
        }
    }

    picker.addEventListener("change", () => {
        open(picker.files);
        picker.value = "";
    });
    // Check dropped files before eframe tries to read their entire contents.
    window.addEventListener("drop", event => {
        event.preventDefault();
        const files = event.dataTransfer.files;
        // eframe handles pictures dropped into the existing comment editor.
        if (files.length && files.length <= 8 && Array.from(files).every(
            file => /\.(png|jpe?g)$/i.test(file.name) && file.size <= 4 * 1024 * 1024
        )) return;
        event.stopImmediatePropagation();
        open(files);
    }, true);
    window.addEventListener("dragover", event => {
        event.preventDefault();
        event.stopImmediatePropagation();
    }, true);
    loading.hidden = true;
    canvas.focus();
    const monitor = setInterval(() => {
        if (editor.failed()) {
            clearInterval(monitor);
            failure("The editor stopped unexpectedly. Reload the page and reopen your last saved copy.");
        }
    }, 1000);
}

start().catch(error => {
    console.error(error);
    failure("Could not start the editor. Check that WebAssembly and WebGL are enabled, then reload this page.");
});
