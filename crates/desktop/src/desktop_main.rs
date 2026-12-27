fn main(_: Args) -> u8 {
    let Ok(buffers) = (unsafe { user::pages(render::BUFFER_SIZE.div_ceil(4096)) }) else { return 1; };
    let d = unsafe { &mut *core::ptr::addr_of_mut!(STATE) };
    d.buffers = buffers;
    d.lock.arm();
    d.load_layout();
    d.preferences();
    palette(d.prefs);
    d.time = clock_bytes(user::time(), d.prefs[SECONDS] != 0);
    d.paint(SCREEN);
    let _ = user::write(b"ZIYOU: DESKTOP_READY\n");
    let mut startup = [0; 1];
    if user::read(b"data/zi-startup", &mut startup) == Ok(1) {
        for i in 0..APP_COUNT {
            if startup[0] & (1 << i) != 0 { d.open(i); }
        }
        d.paint(SCREEN);
    }
    let mut sampled = user::ticks();
    let mut usage_sample: Option<(u32, u32)> = None;
    let mut low_memory = false;
    let mut low_storage = false;
    let mut last_capacity_check = sampled;
    loop {
        let mut pending = None;
        let mut active = false;
        d.pump_paste();
        for i in 0..APP_COUNT {
            if d.windows[i].id == 0 { continue; }
            let first_frame = d.windows[i].frame_len == 0;
            if d.windows[i].poll(&mut d.clipboard, &mut d.clip_len, &mut d.image_request, &mut d.close_request,
                &mut d.terminal_request, i == 0, &mut d.clip_history) {
                active = true;
                if i == 4 && first_frame {
                    let _ = user::write(b"ZIYOU: FREE_KIB ");
                    let mut digits = [0; 10];
                    let _ = user::write(decimal(user::free_pages() * 4, &mut digits));
                    let _ = user::write(b"\n");
                }
                if i == 3 && d.preferences() {
                    palette(d.prefs);
                    damage(&mut pending, SCREEN);
                }
                if d.visible(i) { damage(&mut pending, d.rect(i)); }
            }
            active |= d.windows[i].key_len != 0 || d.windows[i].received != 0;
        }
        if let Some((path, len)) = d.image_request.take() {
            d.open_image(&path[..len]);
            damage(&mut pending, SCREEN);
        }
        if let Some((path, len)) = d.terminal_request.take() {
            let running = d.windows[6].id != 0;
            d.open(6);
            if d.windows[6].id != 0 && d.windows[6].key_len + len + 3 <= d.windows[6].keys.len() {
                d.windows[6].enqueue(&[0xf8, if running { 2 } else { 1 }, (len + 1) as u8]);
                d.windows[6].enqueue(&path[..len]);
            } else if running { d.notify(b"Terminal request could not be queued"); }
            damage(&mut pending, SCREEN);
        }
        if let Some((id, name)) = d.close_request.take() {
            let mut task = aunivra_tiny_abi::TaskInfo::default();
            if user::task(id as usize, &mut task) == Ok(true) && task.name == name {
                if let Some(i) = (0..APP_COUNT).find(|&i| d.windows[i].id == id as usize) {
                    d.close(i); damage(&mut pending, SCREEN);
                }
            }
        }
        let p = user::pointer();
        let pos = ((p & 1023) as u16, ((p >> 10) & 511) as u16);
        let buttons = ((p >> 19) & 7) as u8;
        if pos != d.mouse {
            active = true;
            let old = d.mouse;
            let bar_was_visible = d.bar_visible();
            d.mouse = pos;
            if d.capture != CaptureMode::Off { damage(&mut pending, SCREEN); }
            if let Some(drag) = d.drag {
                if buttons & 1 != 0 {
                    let window = match drag {
                        Drag::Move(i, ..) | Drag::Resize(i, ..) | Drag::Scroll(i, ..) => Some(i),
                        Drag::Client(..) | Drag::Icon(..) => None,
                    };
                    if let Some(i) = window { damage(&mut pending, d.rect(i)); }
                    d.pointer_move(pos.0, pos.1);
                    if let Some(i) = window { damage(&mut pending, d.rect(i)); }
                }
            }
            if bar_was_visible != d.bar_visible() { damage(&mut pending, BAR); }
            damage(&mut pending, Rect::new(old.0, old.1, 8, 16));
            damage(&mut pending, Rect::new(pos.0, pos.1, 8, 16));
        }
        if buttons & 1 != 0 && d.buttons & 1 == 0 {
            active = true; d.click(pos.0, pos.1); damage(&mut pending, SCREEN);
        }
        if buttons & 2 != 0 && d.buttons & 2 == 0 {
            active = true; d.right_click(pos.0, pos.1); damage(&mut pending, SCREEN);
        }
        if buttons & 1 == 0 && d.buttons & 1 != 0 {
            d.release_drag(pos.0, pos.1); damage(&mut pending, SCREEN);
        }
        d.buttons = buttons;
        for _ in 0..32 {
            let Ok(Some(key)) = user::key(false) else { break; };
            active = true;
            if d.menu || d.searching || d.context.is_some() || d.quick || d.clipboard_panel
                || d.lock.mode != LockMode::Off || key >= 0x85 || key == 9 || key == 23
            { damage(&mut pending, SCREEN); }
            d.key(key);
        }
        let now = user::ticks();
        if !d.notice.is_empty() && (now.wrapping_sub(d.notice_until) as i32) >= 0 {
            d.notice = b""; damage(&mut pending, SCREEN);
        }
        if now.wrapping_sub(sampled) >= TICKS_PER_SECOND {
            sampled = now;
            if now.wrapping_sub(last_capacity_check) >= 5 * TICKS_PER_SECOND {
                last_capacity_check = now;
                let memory_warning = user::free_pages() < 128;
                let storage_warning = user::storage_used().is_ok_and(|used| used >= 10);
                if memory_warning && !low_memory { d.notify(b"Low memory"); damage(&mut pending, Rect::new(0, 0, 640, 32)); }
                if storage_warning && !low_storage { d.notify(b"Low storage space"); damage(&mut pending, Rect::new(0, 0, 640, 32)); }
                low_memory = memory_warning;
                low_storage = storage_warning;
            }
            if d.prefs[RESOURCE] != 0 {
                let idle = user::idle_ticks();
                if let Some((then, previous_idle)) = usage_sample {
                    let elapsed = now.wrapping_sub(then).max(1);
                    let idle = idle.wrapping_sub(previous_idle).min(elapsed);
                    d.cpu_percent = ((elapsed - idle) * 100 / elapsed) as u8;
                }
                usage_sample = Some((now, idle));
                let free = user::free_pages();
                let mut used = 0u32;
                for i in 0..64 {
                    let mut task = aunivra_tiny_abi::TaskInfo::default();
                    match user::task(i, &mut task) {
                        Ok(true) => used = used.saturating_add(task.pages),
                        Ok(false) => {}
                        Err(_) => break,
                    }
                }
                d.ram_percent = (u64::from(used) * 100 / u64::from(used.saturating_add(free).max(1))) as u8;
            } else { usage_sample = None; }
            let time = clock_bytes(user::time(), d.prefs[SECONDS] != 0);
            if time != d.time || d.prefs[RESOURCE] != 0 {
                d.time = time; damage(&mut pending, BAR);
            }
        }
        if let Some(rect) = pending { d.paint(rect); }
        let _ = user::sleep(if d.paste.is_some() { 0 } else if active || d.drag.is_some() { 1 } else { TICKS_PER_SECOND / 10 });
    }
}
