#include "keychron-desktop/src/ui.rs.h"
#include <QtCore/QDir>
#include <QtCore/QLockFile>
#include <QtCore/QStandardPaths>
#include <QtCore/QTimer>
#include <QtCore/QTime>
#include <QtGui/QCloseEvent>
#include <QtGui/QPainter>
#include <QtWidgets/QApplication>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QGroupBox>
#include <QtWidgets/QLabel>
#include <QtWidgets/QMenu>
#include <QtWidgets/QPlainTextEdit>
#include <QtWidgets/QProgressBar>
#include <QtWidgets/QPushButton>
#include <QtWidgets/QSlider>
#include <QtWidgets/QSpinBox>
#include <QtWidgets/QSystemTrayIcon>
#include <QtWidgets/QVBoxLayout>
#include <QtNetwork/QLocalServer>
#include <QtNetwork/QLocalSocket>
#include <stdexcept>

#ifdef Q_OS_MACOS
#include "notifications.h"
#endif

namespace keychron {
namespace {
constexpr auto appId = "io.github.darkxanter.KeychronDesktop";

QString text(const rust::String &s) { return QString::fromUtf8(s.data(), qsizetype(s.size())); }

QPixmap drawBadge(int percent, bool charging, int threshold, int side) {
    QPixmap pix(side, side);
    pix.fill(Qt::transparent);
    QPainter p(&pix);
    p.setRenderHint(QPainter::Antialiasing);
    const bool low = threshold && percent >= 0 && percent <= threshold;
    p.setBrush(QColor(charging ? "#7dc8fb" : low ? "#ff8759" : "#5be1bb"));
    p.setPen(Qt::NoPen);
    p.drawRoundedRect(QRectF(0, 0.05 * side, side, 0.90 * side), side * 0.19, side * 0.19);
    p.setPen(QColor("#102631"));
    QFont font = QApplication::font();
    font.setBold(true);
    font.setPixelSize(int(side * (percent == 100 ? 0.44 : 0.63)));
    p.setFont(font);
    p.drawText(pix.rect(), Qt::AlignCenter, percent < 0 ? "K" : QString::number(percent));
    p.end();
    return pix;
}

QIcon badge(int percent, bool charging, int threshold) {
    QIcon icon;
    for (int side : {22, 32, 48, 64, 128, 256})
        icon.addPixmap(drawBadge(percent, charging, threshold, side));
    return icon;
}

QLabel *plain(const QString &value = {}) {
    auto *label = new QLabel(value);
    label->setTextFormat(Qt::PlainText);
    return label;
}

struct DevicePanel : QGroupBox {
    QVBoxLayout *body = new QVBoxLayout(this);
    QLabel *connection = plain();
    QLabel *charge = plain();
    QProgressBar *bar = new QProgressBar;

    explicit DevicePanel(const QString &name) : QGroupBox(name) {
        auto *line = new QHBoxLayout;
        body->addLayout(line);
        line->addWidget(connection);
        line->addStretch();
        line->addWidget(charge);
        auto font = charge->font();
        font.setBold(true);
        charge->setFont(font);
        bar->setTextVisible(false);
        bar->setMaximumHeight(9);
        body->addWidget(bar);
    }

    void updateStatus(const Status &s) {
        connection->setText(s.transport.empty() ? "Проверьте приёмник или кабель"
                                                : text(s.transport));
        charge->setText(text(s.charge));
        bar->setVisible(s.percent >= 0);
        bar->setValue(s.percent);
    }
};

struct Desktop final : QWidget {
    Controller &controller;
    bool smoke;
    QMenu menu;
    QSystemTrayIcon tray;
    QAction *mouseLine = menu.addAction("M5 1K");
    QAction *boardLine = menu.addAction("K10 HE");
    QTimer clock, worker;
    DevicePanel *mouse = new DevicePanel("Keychron M5 1K");
    DevicePanel *board = new DevicePanel("Keychron K10 HE");
    QLabel *status = plain();
    QLabel *message = plain();
    QLabel *boardHint = plain("Для настройки попробуйте режим Cable по USB.");
    QComboBox *stage = new QComboBox;
    QSpinBox *dpi = new QSpinBox;
    QComboBox *profile = new QComboBox;
    QSlider *light = new QSlider(Qt::Horizontal);
    QSpinBox *threshold = new QSpinBox;
    QPushButton *refresh = new QPushButton("Обновить");
    QPushButton *hideButton = new QPushButton("В трей");
    QPlainTextEdit *details = new QPlainTextEdit;
    QWidget *dpiRow, *profileRow, *lightRow;
    int lastStage = -1, lastLight = -1, lastProfile = -1;
    bool writing = false;
    bool trayReady = false;

    explicit Desktop(Controller &state, bool test) : controller(state), smoke(test) {
        setWindowTitle("Keychron Desktop");
        auto *root = new QVBoxLayout(this);
        root->setContentsMargins(20, 18, 20, 18);
        root->setSpacing(14);
        auto *top = new QHBoxLayout;
        root->addLayout(top);
        top->addWidget(status, 1);
        status->setWordWrap(true);
        top->addWidget(refresh);
        top->addWidget(hideButton);
        root->addWidget(mouse);
        root->addWidget(board);
        dpi->setRange(50, 12000);
        dpi->setSingleStep(50);
        dpi->setSuffix(" DPI");
        dpiRow = controls(mouse, {stage, dpi}, Action::Dpi);
        profileRow = controls(board, {profile}, Action::Profile);
        light->setRange(0, 255);
        auto *level = plain();
        level->setMinimumWidth(36);
        connect(light, &QSlider::valueChanged, level, [level](int v) { level->setNum(v); });
        level->setNum(0);
        lightRow = controls(board, {plain("Яркость"), light, level}, Action::Brightness);
        board->body->addWidget(boardHint);
        connect(stage, &QComboBox::currentIndexChanged, this, [this](int index) {
            if (index >= 0)
                dpi->setValue(stage->itemData(index).toInt());
        });
        auto *limits = new QHBoxLayout;
        root->addLayout(limits);
        limits->addWidget(plain("Уведомлять при заряде ≤"));
        limits->addWidget(threshold);
        threshold->setRange(0, 100);
        threshold->setSuffix(" %");
        threshold->setSpecialValueText("Выкл.");
        threshold->setKeyboardTracking(false);
        limits->addStretch();
        connect(threshold, &QSpinBox::valueChanged, this, [this](int value) {
            try {
                controller.set_threshold(value);
                render(false);
            } catch (const std::exception &e) {
                QSignalBlocker block(threshold);
                threshold->setValue(controller.screen().threshold);
                report(e.what());
            }
        });
        message->setWordWrap(true);
        message->hide();
        root->addWidget(message);
        details->setReadOnly(true);
        details->setFixedHeight(120);
        details->hide();
        auto *footer = new QHBoxLayout;
        auto *diag = new QPushButton("Диагностика HID");
        auto *quit = new QPushButton("Выйти");
        diag->setCheckable(true);
        connect(diag, &QPushButton::toggled, details, &QWidget::setVisible);
        footer->addWidget(diag);
        footer->addStretch();
        footer->addWidget(quit);
        root->addLayout(footer);
        root->addWidget(details);
        root->addStretch();
        resize(540, 440);

        mouseLine->setEnabled(false);
        boardLine->setEnabled(false);
        menu.addSeparator();
        menu.addAction("Открыть", this, [this] { present(); });
        menu.addAction("Обновить", this, [this] { begin(); });
        menu.addAction("Выйти", qApp, &QApplication::quit);
        tray.setContextMenu(&menu);
        tray.setIcon(windowIcon());
        tray.setToolTip(windowTitle());
        connect(&tray, &QSystemTrayIcon::activated, this, [this](auto why) {
            if (why == QSystemTrayIcon::Trigger || why == QSystemTrayIcon::DoubleClick)
                present();
        });
        connect(&tray, &QSystemTrayIcon::messageClicked, this, [this] { present(); });
        connect(refresh, &QPushButton::clicked, this, [this] { begin(); });
        connect(hideButton, &QPushButton::clicked, this, &QWidget::close);
        connect(quit, &QPushButton::clicked, qApp, &QApplication::quit);
        connect(&clock, &QTimer::timeout, this, [this] { begin(); });
        connect(&worker, &QTimer::timeout, this, [this] {
            if (!controller.poll())
                return;
            worker.stop();
            busy(false);
            render(true);
            writing = false;
        });
        render(true);
        if (!smoke) {
            tray.show();
            clock.start(120000);
            begin();
        }
    }

    QWidget *controls(DevicePanel *panel, std::initializer_list<QWidget *> items, Action action) {
        auto *row = new QWidget;
        auto *layout = new QHBoxLayout(row);
        layout->setContentsMargins(0, 0, 0, 0);
        for (auto *item : items)
            layout->addWidget(item);
        if (action != Action::Brightness)
            layout->addStretch();
        auto *apply = new QPushButton("Применить");
        layout->addWidget(apply);
        connect(apply, &QPushButton::clicked, this, [this, action] { begin(action); });
        panel->body->addWidget(row);
        return row;
    }

    void present() {
        showNormal();
        raise();
        activateWindow();
    }

    void closeEvent(QCloseEvent *event) override {
        if (!smoke && QSystemTrayIcon::isSystemTrayAvailable()) {
            hide();
            event->ignore();
        } else {
            event->accept();
            qApp->quit();
        }
    }

    void report(const QString &s) {
        message->setText(s);
        message->setVisible(!s.isEmpty());
    }

    void busy(bool running) {
        for (auto *row : {dpiRow, profileRow, lightRow})
            row->setEnabled(!running);
        refresh->setEnabled(!running);
        if (running)
            status->setText(writing ? "Применение и проверка…" : "Чтение устройств…");
    }

    void begin(Action action = Action::Refresh) {
        if (worker.isActive() || smoke)
            return;
        try {
            controller.begin(
                action, action == Action::Dpi ? stage->currentIndex() : profile->currentIndex(),
                action == Action::Dpi ? dpi->value() : light->value());
            writing = action != Action::Refresh;
            busy(true);
            worker.start(60);
        } catch (const std::exception &e) {
            report(e.what());
        }
    }

    void alert(const Status &s, const QString &name) {
        if (smoke || !s.notify)
            return;
        const auto title = name + " · низкий заряд";
        const auto body = QString("Осталось %1%. Подключите USB-кабель.").arg(s.percent);
#ifdef Q_OS_MACOS
        notifyMac(name, title, body);
#else
        tray.showMessage(title, body, QSystemTrayIcon::Warning);
#endif
    }

    void render(bool devices) {
        auto s = controller.screen();
        const QSignalBlocker block(threshold);
        threshold->setValue(s.threshold);
        const auto &main = s.mouse.percent >= 0 ? s.mouse : s.keyboard;
        tray.setIcon(badge(main.percent, main.charging, s.threshold));
        mouseLine->setText("M5 1K    " + text(s.mouse.charge));
        boardLine->setText("K10 HE    " + text(s.keyboard.charge));
        tray.setToolTip(mouseLine->text() + "\n" + boardLine->text());
        alert(s.mouse, "M5 1K");
        alert(s.keyboard, "K10 HE");
        if (!devices)
            return;
        const bool available = !smoke && QSystemTrayIcon::isSystemTrayAvailable();
        if (trayReady && !available && !isVisible())
            present();
        trayReady = available;
        hideButton->setVisible(available);
        status->setText(text(s.info) + "  ·  " + QTime::currentTime().toString("HH:mm:ss"));
        report(text(s.message));
        details->setPlainText(text(s.diagnostics));
        mouse->updateStatus(s.mouse);
        board->updateStatus(s.keyboard);
        boardHint->setVisible(!s.keyboard.transport.empty() && !s.profiles && s.brightness < 0);
        dpiRow->setVisible(!s.stages.empty());
        profileRow->setVisible(s.profiles > 0);
        lightRow->setVisible(s.brightness >= 0);
        // Keep edits when only the battery level changed during a poll.
        bool reset = writing || lastStage != s.active || stage->count() != int(s.stages.size());
        for (int i = 0; !reset && i < stage->count(); ++i)
            reset = stage->itemData(i).toInt() != s.stages[i];
        if (reset) {
            const QSignalBlocker guard(stage);
            stage->clear();
            for (auto value : s.stages)
                stage->addItem(QString("Ступень %1").arg(stage->count() + 1), int(value));
            stage->setCurrentIndex(s.active);
            if (s.active >= 0)
                dpi->setValue(s.stages[s.active]);
            lastStage = s.active;
        }
        if (writing || profile->count() != s.profiles || lastProfile != s.profile) {
            profile->clear();
            for (int i = 0; i < s.profiles; ++i)
                profile->addItem(QString("Профиль HE %1").arg(i + 1));
            profile->setCurrentIndex(s.profile);
            lastProfile = s.profile;
        }
        if (writing || lastLight != s.brightness) {
            light->setValue(s.brightness);
            lastLight = s.brightness;
        }
    }
};
} // namespace

int run(Controller &controller, bool hidden, bool smoke, rust::Str version) {
    int argc = 1;
    char name[] = "keychron-desktop";
    char *args[] = {name, nullptr};
    QApplication app(argc, args);
    app.setApplicationName(name);
    app.setApplicationDisplayName("Keychron Desktop");
    app.setApplicationVersion(QString::fromUtf8(version.data(), qsizetype(version.size())));
    app.setDesktopFileName(appId);
    app.setWindowIcon(QIcon::fromTheme(appId, badge(-1, false, 0)));
    app.setQuitOnLastWindowClosed(false);

    const QString dir = QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation);
    QLockFile lock(dir + "/session.lock");
    QLocalServer server;
    if (!smoke) {
        if (!QDir().mkpath(dir))
            throw std::runtime_error("Cannot create application directory");
        const auto endpoint = dir + "/show";
        lock.setStaleLockTime(0);
        if (!lock.tryLock()) {
            QLocalSocket peer;
            peer.connectToServer(endpoint);
            if (peer.state() != QLocalSocket::ConnectedState && !peer.waitForConnected(1000))
                throw std::runtime_error("Cannot activate existing instance");
            return 0;
        }
        QLocalServer::removeServer(endpoint);
        server.setSocketOptions(QLocalServer::UserAccessOption);
        if (!server.listen(endpoint))
            qWarning() << server.errorString();
    }
    Desktop view(controller, smoke);
    QObject::connect(&server, &QLocalServer::newConnection, &view, [&] {
        while (auto *peer = server.nextPendingConnection())
            peer->deleteLater();
        view.present();
    });
    if (!hidden || !view.trayReady)
        view.show();
    if (smoke) {
        QTimer::singleShot(30, &view, [&] {
            bool ok = !view.grab().isNull() && view.stage->count() == 5 &&
                      view.dpi->value() == 800 && view.profile->count() == 3 &&
                      view.light->value() == 140 && !view.tray.icon().isNull();
            view.stage->setCurrentIndex(2);
            view.render(true);
            ok = ok && view.dpi->value() == 1600 && view.mouse->bar->value() == 17;
            if (qEnvironmentVariableIsSet("KEYCHRON_TEST_IMAGE"))
                ok = view.grab().save(qEnvironmentVariable("KEYCHRON_TEST_IMAGE")) && ok;
            if (qEnvironmentVariableIsSet("KEYCHRON_ICONSET")) {
                QDir dir(qEnvironmentVariable("KEYCHRON_ICONSET"));
                for (int n : {16, 32, 128, 256, 512}) {
                    const auto file = QString("icon_%1x%1").arg(n);
                    ok = drawBadge(-1, false, 0, n).save(dir.filePath(file + ".png")) && ok;
                    ok = drawBadge(-1, false, 0, 2 * n).save(dir.filePath(file + "@2x.png")) && ok;
                }
            }
            app.exit(ok ? 0 : 1);
        });
    }
    return app.exec();
}
} // namespace keychron
