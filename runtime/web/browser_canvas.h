// The browser retains actual CanvasRenderingContext2D drawing state.
EM_JS(void, web_draw, (int id, int op, double x, double y, double w, double h, double extra,
                       const char *p, int n), {
    const api = Module['cwWeb'];
    api.guard(() => {
        const ctx = api.context(id);
        const text = api.text(p, n);
        switch (op) {
            case 0: break;
            case 1: ctx.fillStyle = text; break;
            case 2: ctx.strokeStyle = text; break;
            case 3: ctx.lineWidth = x; break;
            case 4: ctx.font = text; break;
            case 5: ctx.textAlign = text; break;
            case 6: ctx.clearRect(x, y, w, h); break;
            case 7: ctx.fillRect(x, y, w, h); break;
            case 8: ctx.strokeRect(x, y, w, h); break;
            case 9: ctx.fillText(text, x, y); break;
            case 10: ctx.strokeText(text, x, y); break;
            case 11: ctx.beginPath(); break;
            case 12: ctx.closePath(); break;
            case 13: ctx.moveTo(x, y); break;
            case 14: ctx.lineTo(x, y); break;
            case 15: ctx.arc(x, y, w, h, extra, false); break;
            case 16: ctx.arc(x, y, w, h, extra, true); break;
            case 17: ctx.fill(); break;
            case 18: ctx.stroke(); break;
            case 19: ctx.save(); break;
            case 20: ctx.restore(); break;
            case 21: ctx.translate(x, y); break;
            case 22: ctx.scale(x, y); break;
            case 23: ctx.rotate(x); break;
            case 24: ctx.resetTransform(); break;
            case 25: ctx.globalAlpha = x; break;
            case 26: ctx.quadraticCurveTo(x, y, w, h); break;
            case 27: ctx.lineCap = text; break;
            case 28: ctx.lineJoin = text; break;
            default: throw new Error('Unknown Canvas 2D operation');
        }
    });
});

void cweb_draw(void *node, int64_t op, double x, double y, double w, double h, double extra, void *text) {
    if (web_main()) web_draw(web_id(node), (int)op, x, y, w, h, extra, WEB_TEXT(text));
}

EM_JS(double, web_measure, (int id, const char *text, int len), {
    const api = Module['cwWeb'];
    return api.guard(() => id ? api.context(id).measureText(api.text(text, len)).width :
        globalThis.devicePixelRatio || 1);
});

double cweb_measure(void *node, void *text) {
    return web_main() ? web_measure(web_id(node), WEB_TEXT(text)) : 0;
}
