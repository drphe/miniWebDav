function qrSession(panel, onClose) {
    let deadline = 0;
    let timer;
    let reason;
    let closed = false;

    function tick() {
        const seconds = Math.max(0, Math.ceil((deadline - Date.now()) / 1000));
        if (seconds) {
            panel.textContent = `${reason} Đóng phiên sau ${seconds} giây.`;
            timer = setTimeout(tick, Math.max(25, deadline - Date.now() - (seconds - 1) * 1000));
        } else {
            closed = true;
            panel.textContent = 'Phiên đã đóng. Bạn có thể đóng thẻ này.';
            onClose();
            // Some browsers only let scripts close tabs they opened themselves.
            window.close();
        }
    }

    return {
        start(message) {
            reason = message;
            if (deadline) return;
            panel.hidden = false;
            deadline = Date.now() + 10000;
            tick();
        },
        recover() {
            if (!deadline || closed) return;
            clearTimeout(timer);
            deadline = 0;
            panel.hidden = true;
        },
    };
}
