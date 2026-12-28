// Browser integration tests for the real WebAssembly editor. Run after build_web.py --standalone.
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { pathToFileURL } = require("node:url");
const { chromium } = require("playwright");

const root = path.resolve(__dirname, "..");
const site = path.join(root, "dist/web");
const sample = path.join(root, "examples/parallel-tracks.jplan");
const orchard = path.join(root, "examples/orchard-pilot.jplan");
const cli = process.env.JACAPLAN_CLI || path.join(root, "target/debug/jacaplan-cli");
const origin = "https://jacaplan.invalid";
const portable = pathToFileURL(path.join(root, "dist/JacaPlan.html")).href;

async function check(browser, folder, standalone) {
    const page = await browser.newPage({
        viewport: { width: 1440, height: 900 },
        colorScheme: "light",
        acceptDownloads: true,
    });
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    page.on("console", line => {
        if (line.type() === "error") errors.push(line.text().slice(0, 300));
    });
    // Supply the built static assets with the production CSP. Forbid network
    // access in the standalone build and after startup in both versions.
    let loaded = false;
    const policy = fs.readFileSync(path.join(site, "_headers"), "utf8")
        .match(/Content-Security-Policy: (.+)/)[1];
    await page.route(/^https?:/, route => {
        const url = new URL(route.request().url());
        if (loaded || standalone || url.origin !== origin || route.request().method() !== "GET") {
            errors.push("Unexpected request to " + url.origin);
            return route.abort();
        }
        const name = url.pathname === "/" ? "index.html" : url.pathname.slice(1);
        if (!fs.readdirSync(site).includes(name)) return route.abort();
        return route.fulfill({ path: path.join(site, name), headers: { "Content-Security-Policy": policy } });
    });
    const frame = () => page.evaluate(() => new Promise(resolve =>
        requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))));
    const click = async (x, y, count = 1) => {
        await page.mouse.click(x, y, { clickCount: count, delay: 60 });
        await frame();
    };
    const key = async text => {
        await page.keyboard.press(text);
        await frame();
    };
    const title = async expected => {
        await page.waitForFunction(text => document.title === text, expected + " · JacaPlan", { timeout: 6000 });
        await frame();
    };
    const download = async (action, name) => {
        const [file] = await Promise.all([page.waitForEvent("download", { timeout: 6000 }), action()]);
        assert.equal(file.suggestedFilename(), name);
        const copy = path.join(folder, name);
        await file.saveAs(copy);
        return copy;
    };
    try {
        await page.goto(standalone ? portable : origin);
        await title("Untitled plan");
        loaded = true;
        // egui draws a single canvas. Click the first blank row of a new plan.
        if (!standalone) {
            await click(190, 220);
            await page.keyboard.type("New task", { delay: 50 });
            await key("Enter");
            await title("* Untitled plan");
            const created = await download(() => key("Control+s"), "Untitled plan.jplan");
            assert.equal(JSON.parse(fs.readFileSync(created)).plan.tasks[0].name, "New task");
            await title("Untitled plan.jplan");
        }
        const [picker] = await Promise.all([
            page.waitForEvent("filechooser", { timeout: 6000 }),
            standalone ? key("Control+o") : click(130, 15),
        ]);
        await picker.setFiles(sample);
        await title("parallel-tracks.jplan");
        // Extend Bench setup by one working day, using both editing paths.
        if (standalone) {
            await page.mouse.move(716, 258);
            await frame();
            await page.mouse.down();
            await frame();
            await page.mouse.move(869, 258, { steps: 10 });
            await frame();
            await page.mouse.up();
        } else {
            await click(407, 258, 2);
            await key("Control+a");
            await page.keyboard.type("2d", { delay: 65 });
            await key("Enter");
        }
        await title("* parallel-tracks.jplan");

        if (!standalone) {
            await key("Control+z");
            await title("parallel-tracks.jplan");
            await key("Control+Shift+z");
            await title("* parallel-tracks.jplan");
            // Neither invalid input nor a cancelled replacement can lose the edit.
            await page.setInputFiles("#plan", { name: "broken.jplan", mimeType: "application/json", buffer: Buffer.from("{") });
            await frame();
            await key("Escape");
            await page.setInputFiles("#plan", orchard);
            await frame();
            await key("Escape");
            await title("* parallel-tracks.jplan");
        }
        const copy = await download(() => key("Control+s"), "parallel-tracks.jplan");
        const saved = JSON.parse(fs.readFileSync(copy));
        assert.equal(saved.plan.tasks[1].duration_minutes, 960);
        assert.deepEqual(saved.plan.tasks[2].predecessors, [2]);
        const schedule = execFileSync(cli, ["inspect", copy], { encoding: "utf8" });
        assert.match(schedule, /Finish 2026-01-16 17:00/);
        await title("parallel-tracks.jplan");
        await page.setInputFiles("#plan", orchard);
        await title("orchard-pilot.jplan");
        if (!standalone) {
            const large = await download(() => click(205, 15), "orchard-pilot.jplan");
            const inspect = name => execFileSync(cli, ["inspect", name], { encoding: "utf8" });
            assert.equal(inspect(large), inspect(orchard));
        }
        await page.evaluate(content => {
            const dataTransfer = new DataTransfer();
            dataTransfer.items.add(new File([content], "parallel-tracks.jplan"));
            document.querySelector("#editor").dispatchEvent(new DragEvent("drop", {
                dataTransfer, bubbles: true, cancelable: true,
            }));
        }, fs.readFileSync(copy, "utf8"));
        await title("parallel-tracks.jplan");
        page.once("dialog", dialog => dialog.accept("Reopened"));
        const renamed = await download(() => key("Control+Shift+s"), "Reopened.jplan");
        assert.deepEqual(JSON.parse(fs.readFileSync(renamed)), saved);
        await title("Reopened.jplan");
        if (!standalone) {
            // Switch through the other shared desktop views before returning to Gantt.
            for (const x of [117, 185, 266, 341, 424, 518, 605, 50]) await click(x, 51);
            await title("Reopened.jplan");
        }
        assert.deepEqual(errors, []);
        console.log((standalone ? "Standalone" : "Static") + " editor passed");
    } catch (error) {
        await page.screenshot({ path: path.join(root, "target/web-failure.png") });
        console.error(errors, await page.title());
        throw error;
    } finally {
        await page.close();
    }
}

(async () => {
    const browser = await chromium.launch({
        executablePath: process.env.CHROME,
        args: ["--enable-unsafe-swiftshader"],
    });
    const folder = fs.mkdtempSync(path.join(os.tmpdir(), "jacaplan-web-"));
    try {
        await check(browser, folder, false);
        await check(browser, folder, true);
    } finally {
        await browser.close();
        fs.rmSync(folder, { recursive: true, force: true });
    }
})().catch(error => {
    console.error(error);
    process.exitCode = 1;
});
