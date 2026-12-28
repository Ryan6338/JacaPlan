export function pickPlan() {
    document.getElementById("plan").click();
}

export function download(name, bytes) {
    const url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
    try {
        const link = document.createElement("a");
        link.href = url;
        link.download = name;
        document.body.append(link);
        link.click();
        link.remove();
    } finally {
        setTimeout(() => URL.revokeObjectURL(url), 60000);
    }
}

function warn(event) {
    event.preventDefault();
    event.returnValue = true;
}

export function setDirty(dirty) {
    if (dirty) window.addEventListener("beforeunload", warn);
    else window.removeEventListener("beforeunload", warn);
}
