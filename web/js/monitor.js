// ==================== SERVER CONNECTION MONITOR (LEGACY) ====================

var offlineOverlay = null;
var isOffline = false;
var connectionCheckInterval = null;
var isCheckingConnection = false;
var lastConnectionCheck = 0;
var CONNECTION_CHECK_CACHE_TIME = 5000;

function createOfflineOverlay() {
    if (document.getElementById('offlineOverlay')) {
        return document.getElementById('offlineOverlay');
    }

    var overlay = document.createElement('div');
    overlay.id = 'offlineOverlay';
    overlay.style.cssText = 'position:fixed;top:0;left:0;width:100%;height:100%;background:#1C1C1E;display:none;overflow:hidden!important;flex-direction:column;align-items:center;justify-content:center;z-index:999999;color:#F2F2F7;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;padding:24px;box-sizing:border-box;text-align:center;';

    overlay.innerHTML = `
        <div style="margin-bottom:24px;display:flex;flex-direction:column;align-items:center;">
            <svg width="80" height="80" viewBox="0 0 24 24" fill="none" stroke="#FF3B30" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" style="margin-bottom:16px;">
                <circle cx="12" cy="12" r="10" stroke="currentColor" stroke-width="1.5"/>
                <line x1="12" y1="8" x2="12" y2="12" stroke="currentColor" stroke-width="2"/>
                <circle cx="12" cy="16" r="1.5" fill="currentColor" stroke="none"/>
            </svg>
            <h2 style="font-size:22px;font-weight:700;margin:0 0 8px 0;color:#F2F2F7;">
                🔌 Mất kết nối Server
            </h2>
            <p style="font-size:13px;color:#8E8E93;margin:0;opacity:0.7;">
                Vui lòng kiểm tra kết nối mạng hoặc khởi động lại Server.
            </p>
        </div>
        <div style="display:flex;flex-direction:column;align-items:center;gap:12px;">
            <div style="display:flex;align-items:center;gap:10px;font-size:14px;color:#8E8E93;">
                <span id="retrySpinner" style="display:inline-block;animation:spin 1s linear infinite;">⟳</span>
                <span id="retryText">Tự động kết nối lại sau <strong id="retryCountdown">60</strong> giây...</span>
            </div>
            <button onclick="checkServerConnection(true)" 
                style="padding:10px 32px;border-radius:12px;border:none;background:#007AFF;color:white;font-size:15px;font-weight:600;cursor:pointer;font-family:inherit;">
                🔄 Thử lại ngay
            </button>
        </div>
    `;

    if (!document.getElementById('offline-animations')) {
        var style = document.createElement('style');
        style.id = 'offline-animations';
        style.textContent = '@keyframes spin{from{transform:rotate(0deg)}to{transform:rotate(360deg)}}';
        document.head.appendChild(style);
    }

    document.body.appendChild(overlay);
    return overlay;
}

function showOfflineOverlay() {
    if (!offlineOverlay) {
        offlineOverlay = createOfflineOverlay();
    }
    isOffline = true;
    offlineOverlay.style.display = 'flex';
    
    var countdown = 60;
    var countdownEl = document.getElementById('retryCountdown');
    
    if (countdownEl) {
        countdownEl.textContent = countdown;
    }
    
    if (window._countdownInterval) {
        clearInterval(window._countdownInterval);
    }
    
    window._countdownInterval = setInterval(function() {
        countdown--;
        if (countdownEl) {
            countdownEl.textContent = countdown;
        }
        if (countdown <= 0) {
            clearInterval(window._countdownInterval);
            checkServerConnection(true);
        }
    }, 1000);
}

function hideOfflineOverlay() {
    if (offlineOverlay) {
        offlineOverlay.style.display = 'none';
    }
    isOffline = false;
    if (window._countdownInterval) {
        clearInterval(window._countdownInterval);
        window._countdownInterval = null;
    }
}

// Hàm checkServerConnection dùng XMLHttpRequest (tương thích trình duyệt cũ)
function checkServerConnection(force) {
    force = force || false;
    
    var xhr = new XMLHttpRequest();
    var timeoutId = setTimeout(function() {
        xhr.abort();
        if (!isOffline || force) {
            showOfflineOverlay();
        }
    }, 5000);

    xhr.open('GET', '/system/info/public', true);
    xhr.setRequestHeader('Accept', 'application/json');
    
    xhr.onreadystatechange = function() {
        if (xhr.readyState === 4) {
            clearTimeout(timeoutId);
            
            if (xhr.status === 200) {
                try {
                    var data = JSON.parse(xhr.responseText);
                    if (data.ServerName && data.ServerName.trim() !== '') {
                        if (isOffline) {
                            console.log('✅ Đã kết nối lại Server:', data.ServerName);
                            hideOfflineOverlay();
                            if (typeof reloadData === 'function') {
                                setTimeout(reloadData, 500);
                            }
                        }
                        return;
                    }
                } catch (e) {
                    // JSON parse error
                }
            }
            
            if (!isOffline || force) {
                showOfflineOverlay();
            }
        }
    };
    
    xhr.onerror = function() {
        clearTimeout(timeoutId);
        if (!isOffline || force) {
            showOfflineOverlay();
        }
    };
    
    xhr.send();
}

function startConnectionMonitor(intervalMs) {
    intervalMs = intervalMs || 60000;
    
    if (connectionCheckInterval) {
        clearInterval(connectionCheckInterval);
        connectionCheckInterval = null;
    }

    setTimeout(function() {
        checkServerConnection(false);
    }, 1000);

    connectionCheckInterval = setInterval(function() {
        checkServerConnection(false);
    }, intervalMs);

    console.log('🔍 Đã bắt đầu giám sát kết nối Server (mỗi ' + (intervalMs / 1000) + ' giây)');
}

function stopConnectionMonitor() {
    if (connectionCheckInterval) {
        clearInterval(connectionCheckInterval);
        connectionCheckInterval = null;
    }
    if (window._countdownInterval) {
        clearInterval(window._countdownInterval);
        window._countdownInterval = null;
    }
    hideOfflineOverlay();
    console.log('⏹ Đã dừng giám sát kết nối Server');
}

// ==================== CONNECTION UTILITY FUNCTIONS ====================

function ensureServerConnection(force) {
    force = force || false;
    
    return new Promise(function(resolve) {
        // Nếu có cache và không force
        if (!force && (Date.now() - lastConnectionCheck) < CONNECTION_CHECK_CACHE_TIME) {
            resolve(!isOffline);
            return;
        }

        // Kiểm tra bằng XMLHttpRequest
        var xhr = new XMLHttpRequest();
        var timeoutId = setTimeout(function() {
            xhr.abort();
            if (!isOffline || force) {
                showOfflineOverlay();
            }
            resolve(false);
        }, 5000);

        xhr.open('GET', '/system/info/public', true);
        xhr.setRequestHeader('Accept', 'application/json');
        
        xhr.onreadystatechange = function() {
            if (xhr.readyState === 4) {
                clearTimeout(timeoutId);
                lastConnectionCheck = Date.now();
                
                if (xhr.status === 200) {
                    try {
                        var data = JSON.parse(xhr.responseText);
                        if (data.ServerName && data.ServerName.trim() !== '') {
                            if (isOffline) {
                                console.log('✅ Đã kết nối lại Server:', data.ServerName);
                                hideOfflineOverlay();
                                if (typeof reloadData === 'function') {
                                    setTimeout(reloadData, 500);
                                }
                            }
                            resolve(true);
                            return;
                        }
                    } catch (e) {
                        // JSON parse error
                    }
                }
                
                if (!isOffline || force) {
                    showOfflineOverlay();
                }
                resolve(false);
            }
        };
        
        xhr.onerror = function() {
            clearTimeout(timeoutId);
            lastConnectionCheck = Date.now();
            if (!isOffline || force) {
                showOfflineOverlay();
            }
            resolve(false);
        };
        
        xhr.send();
    });
}

// Tự động khởi động monitor khi trang load
document.addEventListener('DOMContentLoaded', function() {
    setTimeout(function() {
        startConnectionMonitor(60000);
    }, 2000);
});

window.addEventListener('beforeunload', function() {
    stopConnectionMonitor();
});