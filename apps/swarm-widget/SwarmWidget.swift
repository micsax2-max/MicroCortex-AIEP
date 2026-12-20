import Cocoa
import Carbon
import Speech
import AVFoundation

// MARK: - Config

struct SwarmPaths {
    static let apiURL = URL(string: "http://127.0.0.1:7420/api/run")!
    static let stateURL = URL(string: "http://127.0.0.1:7420/api/state")!
    static let controlCentreURL = URL(string: "http://127.0.0.1:7420/")!
    static let hostBin = "/Users/annesaxon/cache/cargo-targets/release/swarm-host"
    static let uiBin = "/Users/annesaxon/cache/cargo-targets/release/swarm-ui"
    static let defaultConfig = "/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm/swarm.example.json"
    static let uiLogPath = "/tmp/aiep-swarm-ui.log"
    static let voiceConfigPath = NSHomeDirectory() + "/.config/aiep-swarm/voice.json"
}

// MARK: - On-Device Voice / Wake-Word Listener (SFSpeechRecognizer + AVAudioEngine)

final class VoiceListener {
    private let audioEngine = AVAudioEngine()
    private var recognizer: SFSpeechRecognizer? = SFSpeechRecognizer(locale: Locale(identifier: "en-US")) ?? SFSpeechRecognizer()
    private var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
    private var recognitionTask: SFSpeechRecognitionTask?
    private var debounceTimer: Timer?
    private var pendingCommand: String = ""
    private(set) var isListening: Bool = false
    private(set) var isDictating: Bool = false
    private var dictationBuffer: String = ""

    var onStatus: ((String, NSColor) -> Void)?
    var onPartial: ((String) -> Void)?
    var onCommand: ((String) -> Void)?
    var onDictationFinished: ((String) -> Void)?

    func loadWakeWords() -> [String] {
        var words = ["hey swarm", "hey colony", "ok swarm"]
        if let data = FileManager.default.contents(atPath: SwarmPaths.voiceConfigPath),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let primary = obj["wake_word"] as? String, !primary.isEmpty {
                words = [primary.lowercased()]
            }
            if let alts = obj["alt_wake_words"] as? [String] {
                for a in alts where !a.isEmpty {
                    words.append(a.lowercased())
                }
            }
        }
        return words
    }

    func start() {
        isDictating = false
        guard !isListening else { return }
        SFSpeechRecognizer.requestAuthorization { [weak self] auth in
            DispatchQueue.main.async {
                guard let self = self else { return }
                guard auth == .authorized else {
                    self.onStatus?("Speech permission denied (enable in System Settings → Privacy)", .systemOrange)
                    return
                }
                self.beginSession()
            }
        }
    }

    func startDictation() {
        stop()
        isDictating = true
        dictationBuffer = ""
        SFSpeechRecognizer.requestAuthorization { [weak self] auth in
            DispatchQueue.main.async {
                guard let self = self else { return }
                guard auth == .authorized else {
                    self.isDictating = false
                    self.onStatus?("Speech permission denied (enable in System Settings → Privacy)", .systemOrange)
                    return
                }
                self.beginSession()
            }
        }
    }

    func finishDictation() -> String {
        let text = dictationBuffer.trimmingCharacters(in: .whitespacesAndNewlines)
        isDictating = false
        dictationBuffer = ""
        stop()
        return text
    }

    func stop() {
        isListening = false
        isDictating = false
        debounceTimer?.invalidate()
        debounceTimer = nil
        pendingCommand = ""
        if audioEngine.isRunning {
            audioEngine.stop()
            audioEngine.inputNode.removeTap(onBus: 0)
        }
        recognitionRequest?.endAudio()
        recognitionTask?.cancel()
        recognitionRequest = nil
        recognitionTask = nil
    }

    private func beginSession() {
        stop()
        guard let recognizer = recognizer, recognizer.isAvailable else {
            onStatus?("On-device speech recognizer unavailable", .systemOrange)
            return
        }

        let request = SFSpeechAudioBufferRecognitionRequest()
        request.shouldReportPartialResults = true
        if #available(macOS 10.15, *), recognizer.supportsOnDeviceRecognition {
            request.requiresOnDeviceRecognition = true
        }
        recognitionRequest = request

        let inputNode = audioEngine.inputNode
        let format = inputNode.outputFormat(forBus: 0)
        inputNode.removeTap(onBus: 0)
        inputNode.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
            request.append(buffer)
        }

        do {
            audioEngine.prepare()
            try audioEngine.start()
            isListening = true
            if isDictating {
                onStatus?("🎙 Dictating live… speak freely (say 'stop dictation' or click 🎙 to finish)", .systemPink)
            } else {
                let primaryWake = loadWakeWords().first ?? "hey swarm"
                onStatus?("🎤 Listening locally for \"\(primaryWake)\"…", .systemTeal)
            }
        } catch {
            onStatus?("Mic start failed: \(error.localizedDescription)", .systemRed)
            return
        }

        let wakes = loadWakeWords()
        recognitionTask = recognizer.recognitionTask(with: request) { [weak self] result, error in
            guard let self = self, self.isListening else { return }
            if let result = result {
                let text = result.bestTranscription.formattedString
                let low = text.lowercased()
                if self.isDictating {
                    for stopPhrase in ["stop dictation", "finish dictation", "end dictation"] {
                        if let r = low.range(of: stopPhrase) {
                            let clean = String(text[..<r.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
                            DispatchQueue.main.async {
                                self.dictationBuffer = clean
                                let finalTxt = self.finishDictation()
                                self.onDictationFinished?(finalTxt)
                            }
                            return
                        }
                    }
                    DispatchQueue.main.async {
                        self.dictationBuffer = text
                        self.onPartial?(text)
                    }
                    return
                }
                for wake in wakes {
                    if let range = low.range(of: wake) {
                        let after = String(text[range.upperBound...])
                            .trimmingCharacters(in: CharacterSet(charactersIn: " ,.:!?"))
                        if !after.isEmpty {
                            DispatchQueue.main.async {
                                self.pendingCommand = after
                                self.onPartial?(after)
                                self.debounceTimer?.invalidate()
                                self.debounceTimer = Timer.scheduledTimer(withTimeInterval: 1.35, repeats: false) { [weak self] _ in
                                    self?.firePendingCommand()
                                }
                            }
                        }
                        break
                    }
                }
            }
            if error != nil || (result?.isFinal ?? false) {
                if self.isListening {
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { [weak self] in
                        if self?.isListening == true {
                            self?.beginSession()
                        }
                    }
                }
            }
        }
    }

    private func firePendingCommand() {
        let cmd = pendingCommand.trimmingCharacters(in: .whitespacesAndNewlines)
        pendingCommand = ""
        guard !cmd.isEmpty else { return }
        onCommand?(cmd)
        // Restart recognition buffer cleanly for the next wake word
        if isListening {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [weak self] in
                if self?.isListening == true {
                    self?.beginSession()
                }
            }
        }
    }
}

// MARK: - Carbon Global Hotkey (Option + Space — no Accessibility permission needed)

private var hotKeyHandlerTarget: (() -> Void)?

private func carbonHotKeyCallback(
    _ nextHandler: EventHandlerCallRef?,
    _ theEvent: EventRef?,
    _ userData: UnsafeMutableRawPointer?
) -> OSStatus {
    DispatchQueue.main.async {
        hotKeyHandlerTarget?()
    }
    return noErr
}

final class GlobalHotKey {
    private var hotKeyRef: EventHotKeyRef?
    private var handlerRef: EventHandlerRef?

    func registerOptionSpace(handler: @escaping () -> Void) {
        hotKeyHandlerTarget = handler
        var eventType = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard),
            eventKind: UInt32(kEventHotKeyPressed)
        )
        InstallEventHandler(
            GetApplicationEventTarget(),
            carbonHotKeyCallback,
            1,
            &eventType,
            nil,
            &handlerRef
        )
        let hotKeyID = EventHotKeyID(signature: OSType(0x41494550), id: 1) // 'AIEP'
        // Keycode 49 = Space, optionKey = Option modifier
        RegisterEventHotKey(
            UInt32(kVK_Space),
            UInt32(optionKey),
            hotKeyID,
            GetApplicationEventTarget(),
            0,
            &hotKeyRef
        )
    }
}

// MARK: - Floating Spotlight-Style Panel

final class FloatingPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }

    override func cancelOperation(_ sender: Any?) {
        orderOut(nil)
    }
}

// MARK: - App Delegate

final class AppDelegate: NSObject, NSApplicationDelegate, NSTextFieldDelegate, NSWindowDelegate {
    private var statusItem: NSStatusItem!
    private var panel: FloatingPanel!
    private var inputField: NSTextField!
    private var statusLabel: NSTextField!
    private var outputView: NSTextView!
    private var outputScroll: NSScrollView!
    private var dryRunCheck: NSButton!
    private var autoConfirmCheck: NSButton!
    private var copyButton: NSButton!
    private var detailsButton: NSButton!
    private var showingFullJSON: Bool = false
    private var lastFriendlyOutput: String = ""
    private var micButton: NSButton!
    private var dictateButton: NSButton!
    private var voiceMenuItem: NSMenuItem!
    private var dictateMenuItem: NSMenuItem!
    private var speakRepliesMenuItem: NSMenuItem!
    private var speakRepliesEnabled: Bool = true
    private let speechSynth = NSSpeechSynthesizer()
    private let hotKey = GlobalHotKey()
    private let voiceListener = VoiceListener()
    private var lastRawOutput: String = ""
    private var uiServerProcess: Process?

    func applicationDidFinishLaunching(_ notification: Notification) {
        setupMenuBar()
        setupPanel()
        setupVoiceCallbacks()
        ensureControlCentreRunning(then: nil)
        hotKey.registerOptionSpace { [weak self] in
            self?.togglePanel()
        }
        // Pop open once on initial launch so the user immediately sees it.
        showPanel()
    }

    func applicationWillTerminate(_ notification: Notification) {
        voiceListener.stop()
        stopSpeakingNow()
        if let proc = uiServerProcess, proc.isRunning {
            proc.terminate()
        }
    }

    private func speakAloud(_ text: String) {
        guard speakRepliesEnabled else { return }
        DispatchQueue.main.async {
            if self.speechSynth.isSpeaking {
                self.speechSynth.stopSpeaking()
            }
            if let data = FileManager.default.contents(atPath: SwarmPaths.voiceConfigPath),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                if let r = obj["rate"] as? Int {
                    self.speechSynth.rate = Float(r)
                }
            }
            self.speechSynth.startSpeaking(text)
        }
    }

    @objc private func stopSpeakingNow() {
        DispatchQueue.main.async {
            self.speechSynth.stopSpeaking()
        }
        // Also stop any background `aiep-voice` `say` process cleanly.
        let kill = Process()
        kill.executableURL = URL(fileURLWithPath: "/usr/bin/killall")
        kill.arguments = ["say"]
        try? kill.run()
    }

    @objc private func toggleSpeakReplies() {
        speakRepliesEnabled.toggle()
        speakRepliesMenuItem?.state = speakRepliesEnabled ? .on : .off
        if speakRepliesEnabled {
            speakAloud("Spoken confirmations enabled.")
        } else {
            stopSpeakingNow()
        }
    }

    private func setupVoiceCallbacks() {
        voiceListener.onStatus = { [weak self] msg, color in
            DispatchQueue.main.async {
                self?.statusLabel.stringValue = msg
                self?.statusLabel.textColor = color
            }
        }
        voiceListener.onPartial = { [weak self] heard in
            DispatchQueue.main.async {
                self?.inputField.stringValue = heard
                self?.statusLabel.stringValue = "🎤 Heard: \(heard)"
                self?.statusLabel.textColor = .systemTeal
            }
        }
        voiceListener.onCommand = { [weak self] cmd in
            DispatchQueue.main.async {
                guard let self = self else { return }
                self.showPanel()
                self.inputField.stringValue = cmd
                self.runClicked()
            }
        }
        voiceListener.onDictationFinished = { [weak self] rawText in
            DispatchQueue.main.async {
                guard let self = self else { return }
                self.dictateMenuItem?.state = .off
                self.dictateButton?.title = "🎙"
                self.statusItem.button?.title = " Swarm"
                guard !rawText.isEmpty else {
                    self.statusLabel.stringValue = "Dictation cancelled (nothing heard)"
                    self.statusLabel.textColor = NSColor(white: 0.72, alpha: 1.0)
                    return
                }
                self.showPanel()
                self.inputField.stringValue = "dictate: \(rawText)"
                self.runClicked()
            }
        }
    }

    @objc private func toggleDictation() {
        if voiceListener.isDictating {
            let finalTxt = voiceListener.finishDictation()
            dictateMenuItem?.state = .off
            dictateButton?.title = "🎙"
            statusItem.button?.title = " Swarm"
            if !finalTxt.isEmpty {
                showPanel()
                inputField.stringValue = "dictate: \(finalTxt)"
                runClicked()
            } else {
                statusLabel.stringValue = "Dictation stopped"
                statusLabel.textColor = NSColor(white: 0.72, alpha: 1.0)
            }
        } else {
            voiceMenuItem?.state = .off
            micButton?.title = "🎤"
            showPanel()
            inputField.stringValue = ""
            voiceListener.startDictation()
            dictateMenuItem?.state = .on
            dictateButton?.title = "⏹"
            statusItem.button?.title = " 🎙 Dictating"
        }
    }

    @objc private func toggleVoiceListening() {
        if voiceListener.isListening {
            voiceListener.stop()
            voiceMenuItem?.state = .off
            micButton?.title = "🎤"
            statusItem.button?.title = " Swarm"
            statusLabel.stringValue = "Voice listening paused · ⌥Space to toggle"
            statusLabel.textColor = NSColor(white: 0.72, alpha: 1.0)
        } else {
            voiceListener.start()
            voiceMenuItem?.state = .on
            micButton?.title = "🔴"
            statusItem.button?.title = " 🎤 Swarm"
        }
    }

    private func setupMenuBar() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let btn = statusItem.button {
            if let icon = Bundle.main.image(forResource: "AppIcon") {
                icon.size = NSSize(width: 18, height: 18)
                btn.image = icon
                btn.imagePosition = .imageLeading
                btn.title = " Swarm"
            } else {
                btn.title = "✦ Swarm"
            }
            btn.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        }
        let menu = NSMenu()
        let toggleItem = NSMenuItem(title: "Toggle Widget (⌥Space)", action: #selector(togglePanel), keyEquivalent: "")
        toggleItem.target = self
        menu.addItem(toggleItem)

        voiceMenuItem = NSMenuItem(title: "Hands-Free Voice (Hey Swarm)", action: #selector(toggleVoiceListening), keyEquivalent: "")
        voiceMenuItem.target = self
        menu.addItem(voiceMenuItem)

        dictateMenuItem = NSMenuItem(title: "Start Live Dictation", action: #selector(toggleDictation), keyEquivalent: "")
        dictateMenuItem.target = self
        menu.addItem(dictateMenuItem)

        speakRepliesMenuItem = NSMenuItem(title: "Speak Status & Confirmations", action: #selector(toggleSpeakReplies), keyEquivalent: "")
        speakRepliesMenuItem.target = self
        speakRepliesMenuItem.state = .on
        menu.addItem(speakRepliesMenuItem)

        let stopSpeakItem = NSMenuItem(title: "Stop Speaking", action: #selector(stopSpeakingNow), keyEquivalent: "")
        stopSpeakItem.target = self
        menu.addItem(stopSpeakItem)

        let ccItem = NSMenuItem(title: "Open Control Centre", action: #selector(openControlCentre), keyEquivalent: "")
        ccItem.target = self
        menu.addItem(ccItem)

        let restartItem = NSMenuItem(title: "Restart Control Centre", action: #selector(restartControlCentre), keyEquivalent: "")
        restartItem.target = self
        menu.addItem(restartItem)

        menu.addItem(NSMenuItem.separator())

        let haltItem = NSMenuItem(title: "Emergency HALT", action: #selector(triggerHalt), keyEquivalent: "")
        haltItem.target = self
        menu.addItem(haltItem)

        let resumeItem = NSMenuItem(title: "Resume Colony", action: #selector(triggerResume), keyEquivalent: "")
        resumeItem.target = self
        menu.addItem(resumeItem)

        menu.addItem(NSMenuItem.separator())

        let quitItem = NSMenuItem(title: "Quit Swarm Widget", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(quitItem)
        statusItem.menu = menu
    }

    private func setupPanel() {
        let width: CGFloat = 680
        let collapsedHeight: CGFloat = 112
        let rect = NSRect(x: 0, y: 0, width: width, height: collapsedHeight)

        panel = FloatingPanel(
            contentRect: rect,
            styleMask: [.titled, .fullSizeContentView, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.isMovableByWindowBackground = true
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.backgroundColor = .clear
        panel.isOpaque = false
        panel.hasShadow = true
        panel.appearance = NSAppearance(named: .darkAqua)
        panel.delegate = self

        let visual = NSVisualEffectView(frame: rect)
        visual.appearance = NSAppearance(named: .darkAqua)
        visual.material = .hudWindow
        visual.blendingMode = .behindWindow
        visual.state = .active
        visual.wantsLayer = true
        visual.layer?.backgroundColor = NSColor(calibratedRed: 0.08, green: 0.10, blue: 0.15, alpha: 0.92).cgColor
        visual.layer?.cornerRadius = 16
        visual.layer?.masksToBounds = true
        visual.layer?.borderWidth = 1
        visual.layer?.borderColor = NSColor(calibratedRed: 0.36, green: 0.61, blue: 0.96, alpha: 0.35).cgColor
        visual.autoresizingMask = [.width, .height]
        panel.contentView = visual

        // Prompt input
        inputField = NSTextField(frame: NSRect(x: 18, y: collapsedHeight - 52, width: width - 202, height: 34))
        inputField.placeholderAttributedString = NSAttributedString(
            string: "Ask aiep-swarm… (e.g. Open file aurora_peaks.png · @guard audit startup items)",
            attributes: [
                .foregroundColor: NSColor(calibratedRed: 0.60, green: 0.67, blue: 0.78, alpha: 1.0),
                .font: NSFont.systemFont(ofSize: 15, weight: .regular),
            ]
        )
        inputField.font = NSFont.systemFont(ofSize: 16, weight: .regular)
        inputField.textColor = NSColor(calibratedRed: 0.95, green: 0.97, blue: 1.0, alpha: 1.0)
        inputField.backgroundColor = .clear
        inputField.isBordered = false
        inputField.focusRingType = .none
        inputField.delegate = self
        inputField.autoresizingMask = [.width, .minYMargin]
        visual.addSubview(inputField)

        // Dictation toggle button
        dictateButton = NSButton(title: "🎙", target: self, action: #selector(toggleDictation))
        dictateButton.frame = NSRect(x: width - 176, y: collapsedHeight - 50, width: 38, height: 30)
        dictateButton.bezelStyle = .rounded
        dictateButton.toolTip = "Start/Stop live on-device dictation (say 'comma', 'full stop', 'new paragraph')"
        dictateButton.autoresizingMask = [.minXMargin, .minYMargin]
        visual.addSubview(dictateButton)

        // Mic toggle button
        micButton = NSButton(title: "🎤", target: self, action: #selector(toggleVoiceListening))
        micButton.frame = NSRect(x: width - 134, y: collapsedHeight - 50, width: 38, height: 30)
        micButton.bezelStyle = .rounded
        micButton.toolTip = "Toggle hands-free on-device voice listening (Hey Swarm)"
        micButton.autoresizingMask = [.minXMargin, .minYMargin]
        visual.addSubview(micButton)

        // Run button
        let runBtn = NSButton(title: "Run ↵", target: self, action: #selector(runClicked))
        runBtn.frame = NSRect(x: width - 90, y: collapsedHeight - 50, width: 72, height: 30)
        runBtn.bezelStyle = .rounded
        runBtn.keyEquivalent = "\r"
        runBtn.autoresizingMask = [.minXMargin, .minYMargin]
        visual.addSubview(runBtn)

        // Divider
        let div = NSBox(frame: NSRect(x: 16, y: collapsedHeight - 62, width: width - 32, height: 1))
        div.boxType = .separator
        div.autoresizingMask = [.width, .minYMargin]
        visual.addSubview(div)

        // Bottom bar: status + toggles + Copy + Control Centre
        statusLabel = NSTextField(labelWithString: "⌥Space to toggle · Esc to hide")
        statusLabel.frame = NSRect(x: 18, y: 14, width: 280, height: 20)
        statusLabel.font = NSFont.systemFont(ofSize: 11, weight: .medium)
        statusLabel.textColor = NSColor(white: 0.72, alpha: 1.0)
        statusLabel.autoresizingMask = [.width, .maxYMargin]
        visual.addSubview(statusLabel)

        dryRunCheck = NSButton(checkboxWithTitle: "Dry run", target: nil, action: nil)
        dryRunCheck.frame = NSRect(x: width - 434, y: 14, width: 70, height: 20)
        dryRunCheck.font = NSFont.systemFont(ofSize: 11)
        dryRunCheck.autoresizingMask = [.minXMargin, .maxYMargin]
        visual.addSubview(dryRunCheck)

        autoConfirmCheck = NSButton(checkboxWithTitle: "Auto-confirm", target: nil, action: nil)
        autoConfirmCheck.frame = NSRect(x: width - 360, y: 14, width: 102, height: 20)
        autoConfirmCheck.font = NSFont.systemFont(ofSize: 11)
        autoConfirmCheck.autoresizingMask = [.minXMargin, .maxYMargin]
        visual.addSubview(autoConfirmCheck)

        copyButton = NSButton(title: "Copy", target: self, action: #selector(copyOutput))
        copyButton.frame = NSRect(x: width - 252, y: 11, width: 54, height: 24)
        copyButton.bezelStyle = .rounded
        copyButton.font = NSFont.systemFont(ofSize: 11)
        copyButton.isHidden = true
        copyButton.autoresizingMask = [.minXMargin, .maxYMargin]
        visual.addSubview(copyButton)

        detailsButton = NSButton(title: "Details {}", target: self, action: #selector(toggleDetails))
        detailsButton.frame = NSRect(x: width - 194, y: 11, width: 82, height: 24)
        detailsButton.bezelStyle = .rounded
        detailsButton.font = NSFont.systemFont(ofSize: 11)
        detailsButton.isHidden = true
        detailsButton.autoresizingMask = [.minXMargin, .maxYMargin]
        visual.addSubview(detailsButton)

        let ccBtn = NSButton(title: "Control Centre", target: self, action: #selector(openControlCentre))
        ccBtn.frame = NSRect(x: width - 108, y: 11, width: 92, height: 24)
        ccBtn.bezelStyle = .rounded
        ccBtn.font = NSFont.systemFont(ofSize: 11)
        ccBtn.autoresizingMask = [.minXMargin, .maxYMargin]
        visual.addSubview(ccBtn)

        // Expandable output area (hidden until first run)
        outputScroll = NSScrollView(frame: NSRect(x: 16, y: 44, width: width - 32, height: 0))
        outputScroll.hasVerticalScroller = true
        outputScroll.drawsBackground = false
        outputScroll.isHidden = true
        outputScroll.autoresizingMask = [.width, .height]

        outputView = NSTextView(frame: outputScroll.bounds)
        outputView.isEditable = false
        outputView.isSelectable = true
        outputView.drawsBackground = true
        outputView.backgroundColor = NSColor(calibratedRed: 0.05, green: 0.06, blue: 0.10, alpha: 0.95)
        outputView.textColor = NSColor(calibratedRed: 0.90, green: 0.94, blue: 1.0, alpha: 1.0)
        outputView.font = NSFont.monospacedSystemFont(ofSize: 11.5, weight: .regular)
        outputView.textContainerInset = NSSize(width: 8, height: 8)
        outputView.autoresizingMask = [.width, .height]
        outputScroll.documentView = outputView
        visual.addSubview(outputScroll)
    }

    @objc private func togglePanel() {
        if panel.isVisible {
            panel.orderOut(nil)
        } else {
            showPanel()
        }
    }

    private func showPanel() {
        let screen = NSScreen.main ?? NSScreen.screens.first
        if let sf = screen?.visibleFrame {
            let x = sf.midX - panel.frame.width / 2
            let y = sf.maxY - panel.frame.height - 140
            panel.setFrameOrigin(NSPoint(x: x, y: y))
        }
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(inputField)
        inputField.selectText(nil)
    }

    func windowDidResignKey(_ notification: Notification) {
        panel.orderOut(nil)
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        if commandSelector == #selector(NSResponder.insertNewline(_:)) {
            runClicked()
            return true
        }
        if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
            panel.orderOut(nil)
            return true
        }
        return false
    }

    @objc private func runClicked() {
        let prompt = inputField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty else { return }

        let dryRun = (dryRunCheck.state == .on)
        let autoConfirm = (autoConfirmCheck.state == .on)
        statusLabel.stringValue = "Running…"
        statusLabel.textColor = NSColor.systemBlue

        let low = prompt.lowercased()
        let isSpeechPrompt = low.hasPrefix("say ") || low.hasPrefix("speak ") || low.hasPrefix("read ") || low == "stop speaking"
        if !isSpeechPrompt && !dryRun {
            let shortPrompt = prompt.count > 60 ? String(prompt.prefix(60)) : prompt
            speakAloud("On it. \(shortPrompt)")
        }

        sendToSwarm(prompt: prompt, dryRun: dryRun, autoConfirm: autoConfirm) { [weak self] result in
            DispatchQueue.main.async {
                self?.displayResult(result, suppressSpeech: isSpeechPrompt)
            }
        }
    }

    private func displayResult(_ rawJSON: String, suppressSpeech: Bool = false) {
        lastRawOutput = rawJSON
        showingFullJSON = false
        let expandedHeight: CGFloat = 290
        if panel.frame.height < expandedHeight {
            var frame = panel.frame
            let delta = expandedHeight - frame.height
            frame.origin.y -= delta
            frame.size.height = expandedHeight
            panel.setFrame(frame, display: true, animate: true)
        }
        outputScroll.isHidden = false
        copyButton.isHidden = false
        detailsButton.isHidden = false
        detailsButton.title = "Details {}"

        var summary = "Done"
        var pretty = rawJSON
        var friendly = rawJSON
        var ok = false

        if let data = rawJSON.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            ok = (obj["ok"] as? Bool) ?? false
            let ms = obj["elapsed_ms"] as? Int ?? 0
            let steps = (obj["steps"] as? [[String: Any]]) ?? []
            let targets = steps.compactMap { $0["target"] as? String }.joined(separator: " → ")
            if ok {
                summary = "✓ [\(targets.isEmpty ? "swarm" : targets)] · \(ms) ms"
            } else if let err = obj["error"] as? String {
                summary = "✗ \(err)"
            } else {
                summary = "✗ [\(targets)] failed · \(ms) ms"
            }
            if let pd = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys]),
               let ps = String(data: pd, encoding: .utf8) {
                pretty = ps
            }
            friendly = Self.formatFriendly(obj)
        }

        lastRawOutput = pretty
        lastFriendlyOutput = friendly
        statusLabel.stringValue = summary
        statusLabel.textColor = ok ? NSColor.systemGreen : NSColor.systemRed
        outputView.font = NSFont.systemFont(ofSize: 13.5, weight: .regular)
        outputView.string = friendly

        if !suppressSpeech,
           let data = rawJSON.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            let steps = (obj["steps"] as? [[String: Any]]) ?? []
            let firstTarget = (steps.first?["target"] as? String) ?? "colony"
            let outcomeStatus = (steps.first?["outcome"] as? [String: Any])?["status"] as? String ?? ""
            if outcomeStatus == "needs_confirm" {
                speakAloud("Confirmation needed for \(firstTarget). Tick Auto-confirm to run.")
            } else if ok {
                speakAloud("Done with \(firstTarget).")
            } else {
                speakAloud("Sorry, \(firstTarget) hit an error.")
            }
        }
    }

    /// Try warm `swarm-ui` HTTP API first (~5ms); fall back to `swarm-host run --json` CLI if server isn't running.
    private func sendToSwarm(
        prompt: String,
        dryRun: Bool,
        autoConfirm: Bool,
        completion: @escaping (String) -> Void
    ) {
        var req = URLRequest(url: SwarmPaths.apiURL)
        req.httpMethod = "POST"
        req.timeoutInterval = 3.0
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let payload: [String: Any] = [
            "prompt": prompt,
            "dry_run": dryRun,
            "auto_confirm": autoConfirm,
        ]
        req.httpBody = try? JSONSerialization.data(withJSONObject: payload)

        URLSession.shared.dataTask(with: req) { data, response, error in
            if error == nil,
               let http = response as? HTTPURLResponse,
               http.statusCode == 200,
               let data = data,
               let text = String(data: data, encoding: .utf8),
               !text.isEmpty {
                completion(text)
                return
            }
            // Fallback: invoke swarm-host CLI directly.
            DispatchQueue.global(qos: .userInitiated).async {
                let out = Self.runHostCLI(prompt: prompt, dryRun: dryRun, autoConfirm: autoConfirm)
                completion(out)
            }
        }.resume()
    }

    private static func runHostCLI(prompt: String, dryRun: Bool, autoConfirm: Bool) -> String {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: SwarmPaths.hostBin)
        var args = ["--config", SwarmPaths.defaultConfig, "run", "--json"]
        if dryRun { args.append("--dry-run") }
        if autoConfirm { args.append("--yes") }
        args.append(prompt)
        proc.arguments = args

        let pipe = Pipe()
        proc.standardOutput = pipe
        proc.standardError = pipe
        do {
            try proc.run()
            proc.waitUntilExit()
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            return String(data: data, encoding: .utf8) ?? "{\"ok\":false,\"error\":\"no output\"}"
        } catch {
            return "{\"ok\":false,\"error\":\"failed to launch swarm-host: \(error.localizedDescription)\"}"
        }
    }

    @objc private func toggleDetails() {
        showingFullJSON.toggle()
        if showingFullJSON {
            detailsButton.title = "Summary"
            outputView.font = NSFont.monospacedSystemFont(ofSize: 11.5, weight: .regular)
            outputView.string = lastRawOutput
        } else {
            detailsButton.title = "Details {}"
            outputView.font = NSFont.systemFont(ofSize: 13.5, weight: .regular)
            outputView.string = lastFriendlyOutput
        }
    }

    private static func formatFriendly(_ obj: [String: Any]) -> String {
        guard let steps = obj["steps"] as? [[String: Any]], !steps.isEmpty else {
            if let err = obj["error"] as? String { return "Error: \(err)" }
            return (obj["ok"] as? Bool == true) ? "Done." : "No output."
        }
        var lines: [String] = []
        for s in steps {
            let target = (s["target"] as? String) ?? "swarm"
            guard let outcome = s["outcome"] as? [String: Any] else { continue }
            let status = (outcome["status"] as? String) ?? ""
            if status == "needs_confirm" {
                let reason = (outcome["reason"] as? String) ?? "Confirmation required"
                lines.append("⚠ \(target): \(reason)\nTick Auto-confirm to run immediately.")
                continue
            }
            if status == "dry_run" {
                lines.append("Dry run → \(target)")
                continue
            }
            if let msg = outcome["message"] as? String, status != "executed" {
                lines.append("✗ \(target): \(msg)")
                continue
            }
            guard let res = outcome["result"] as? [String: Any] else {
                lines.append("✓ \(target) completed.")
                continue
            }

            // Tailored clean readouts per specialist result shape!
            if let corrected = res["corrected"] as? String {
                let copied = (res["copied_to_clipboard"] as? Bool) == true ? "  (Copied to clipboard ✓)" : ""
                lines.append("\(corrected)\(copied)")
            } else if let answer = res["answer"] as? String {
                lines.append(answer)
            } else if let output = res["output"] as? String, !output.isEmpty {
                let app = (res["app"] as? String) ?? target
                lines.append("\(app): \(output)")
            } else if let topPath = res["top_path"] as? String {
                let count = (res["count"] as? Int) ?? 1
                lines.append("Found \(count) match(es):\n\(topPath)")
            } else if let docPath = res["path"] as? String {
                lines.append("Saved / opened:\n\(docPath)")
            } else if let lead = res["recommended_lead"] as? String {
                let total = (res["neurons_indexed"] as? Int) ?? 0
                let us = (res["thalamus_latency_us"] as? Int) ?? 0
                lines.append("Pinhead Brain lead: \(lead)\n(\(total) neurons · \(us) µs)")
            } else if let totalN = res["neurons_total"] as? Int {
                let ram = (res["approx_ram_mb"] as? Double) ?? 0
                let syn = (res["synapses_count"] as? Int) ?? 0
                lines.append("Pinhead Brain: \(totalN) neurons · \(ram) MB RAM · \(syn) synapses")
            } else if let active = res["active_count"] as? Int, let prob = res["probation_count"] as? Int {
                lines.append("Colony Nurse: \(active) active drones · \(prob) in probation")
            } else if let text = res["text"] as? String, (res["spoken"] as? Bool) == true {
                lines.append("🔊 Speaking: \(text)")
            } else if let note = res["note"] as? String {
                lines.append(note)
            } else if let url = res["url"] as? String {
                lines.append("Opened: \(url)")
            } else if let windows = res["windows"] as? [[String: Any]] {
                let titles = windows.prefix(8).compactMap { w -> String? in
                    let app = (w["app"] as? String) ?? ""
                    let title = (w["title"] as? String) ?? ""
                    return title.isEmpty ? app : "\(app) — \(title)"
                }
                lines.append("Open windows (\(windows.count)):\n" + titles.joined(separator: "\n"))
            } else {
                // Clean key: value summary (max 6 top-level scalar fields)
                var parts: [String] = []
                for (k, v) in res.sorted(by: { $0.key < $1.key }) {
                    if let str = v as? String, str.count < 120 { parts.append("\(k): \(str)") }
                    else if let num = v as? NSNumber { parts.append("\(k): \(num)") }
                    if parts.count >= 6 { break }
                }
                lines.append(parts.isEmpty ? "✓ \(target) completed." : parts.joined(separator: "\n"))
            }
        }
        return lines.isEmpty ? "Done." : lines.joined(separator: "\n\n")
    }

    @objc private func copyOutput() {
        NSPasteboard.general.clearContents()
        let textToCopy = showingFullJSON ? lastRawOutput : lastFriendlyOutput
        NSPasteboard.general.setString(textToCopy, forType: .string)
        statusLabel.stringValue = showingFullJSON ? "Copied full JSON to clipboard" : "Copied summary to clipboard"
        statusLabel.textColor = NSColor.systemGreen
    }

    @objc private func openControlCentre() {
        ensureControlCentreRunning {
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/usr/bin/open")
            proc.arguments = ["http://127.0.0.1:7420/"]
            try? proc.run()
        }
    }

    @objc private func restartControlCentre() {
        if let proc = uiServerProcess, proc.isRunning {
            proc.terminate()
            proc.waitUntilExit()
        }
        uiServerProcess = nil
        spawnUIServer()
        DispatchQueue.main.async {
            self.statusLabel.stringValue = "Control Centre restarted on :7420"
            self.statusLabel.textColor = NSColor.systemGreen
        }
    }

    private func ensureControlCentreRunning(then completion: (() -> Void)?) {
        var req = URLRequest(url: SwarmPaths.stateURL)
        req.timeoutInterval = 0.6
        URLSession.shared.dataTask(with: req) { [weak self] _, response, error in
            if error == nil, let http = response as? HTTPURLResponse, http.statusCode == 200 {
                DispatchQueue.main.async { completion?() }
                return
            }
            DispatchQueue.main.async {
                self?.spawnUIServer()
                // Give swarm-ui ~400ms to bind port 7420 before opening the browser.
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) {
                    completion?()
                }
            }
        }.resume()
    }

    private func spawnUIServer() {
        if let existing = uiServerProcess, existing.isRunning {
            return
        }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: SwarmPaths.uiBin)
        proc.arguments = ["--config", SwarmPaths.defaultConfig, "--port", "7420"]
        if FileManager.default.createFile(atPath: SwarmPaths.uiLogPath, contents: nil),
           let logHandle = FileHandle(forWritingAtPath: SwarmPaths.uiLogPath) {
            proc.standardOutput = logHandle
            proc.standardError = logHandle
        } else {
            proc.standardOutput = FileHandle.nullDevice
            proc.standardError = FileHandle.nullDevice
        }
        do {
            try proc.run()
            uiServerProcess = proc
        } catch {
            statusLabel.stringValue = "Could not start swarm-ui: \(error.localizedDescription)"
            statusLabel.textColor = NSColor.systemRed
        }
    }

    @objc private func triggerHalt() {
        runSimpleCLI(["halt", "--reason", "halted from SwarmWidget"])
        statusLabel.stringValue = "Colony HALTED"
        statusLabel.textColor = NSColor.systemRed
    }

    @objc private func triggerResume() {
        runSimpleCLI(["resume"])
        statusLabel.stringValue = "Colony resumed"
        statusLabel.textColor = NSColor.systemGreen
    }

    private func runSimpleCLI(_ subargs: [String]) {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: SwarmPaths.hostBin)
        proc.arguments = ["--config", SwarmPaths.defaultConfig] + subargs
        try? proc.run()
    }
}

// MARK: - Main

let app = NSApplication.shared
app.setActivationPolicy(.accessory) // Menu bar + floating panel only (no Dock clutter)
let delegate = AppDelegate()
app.delegate = delegate
app.run()
