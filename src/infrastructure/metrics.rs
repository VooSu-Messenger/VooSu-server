use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub struct ProcessMetrics {
    pub ws_connects: AtomicU64,
    pub ws_disconnects: AtomicU64,
    pub ws_bad_packets: AtomicU64,
    pub ws_ctrl_errors: AtomicU64,
    pub pub_accepted: AtomicU64,
    pub pub_rate_limited: AtomicU64,
}

impl ProcessMetrics {
    pub fn snapshot_text(&self) -> String {
        format!(
            concat!(
                "# HELP voosu_ws_connects_total WebSocket connections accepted\n",
                "# TYPE voosu_ws_connects_total counter\n",
                "voosu_ws_connects_total {}\n",
                "# HELP voosu_ws_disconnects_total WebSocket connections closed\n",
                "# TYPE voosu_ws_disconnects_total counter\n",
                "voosu_ws_disconnects_total {}\n",
                "# HELP voosu_ws_bad_packets_total Unparseable WS packets\n",
                "# TYPE voosu_ws_bad_packets_total counter\n",
                "voosu_ws_bad_packets_total {}\n",
                "# HELP voosu_ws_ctrl_errors_total CTRL replies with code >= 400\n",
                "# TYPE voosu_ws_ctrl_errors_total counter\n",
                "voosu_ws_ctrl_errors_total {}\n",
                "# HELP voosu_pub_accepted_total Accepted {{pub}} messages\n",
                "# TYPE voosu_pub_accepted_total counter\n",
                "voosu_pub_accepted_total {}\n",
                "# HELP voosu_pub_rate_limited_total {{pub}} rejected with 429\n",
                "# TYPE voosu_pub_rate_limited_total counter\n",
                "voosu_pub_rate_limited_total {}\n",
            ),
            self.ws_connects.load(Ordering::Relaxed),
            self.ws_disconnects.load(Ordering::Relaxed),
            self.ws_bad_packets.load(Ordering::Relaxed),
            self.ws_ctrl_errors.load(Ordering::Relaxed),
            self.pub_accepted.load(Ordering::Relaxed),
            self.pub_rate_limited.load(Ordering::Relaxed),
        )
    }

    pub fn inc_ws_connect(&self) {
        self.ws_connects.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_ws_disconnect(&self) {
        self.ws_disconnects.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_ws_bad_packet(&self) {
        self.ws_bad_packets.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_ws_ctrl_error(&self) {
        self.ws_ctrl_errors.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_pub_accepted(&self) {
        self.pub_accepted.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_pub_rate_limited(&self) {
        self.pub_rate_limited.fetch_add(1, Ordering::Relaxed);
    }
}
