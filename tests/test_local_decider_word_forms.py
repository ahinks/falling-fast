"""Word forms in the offline decider's risk check (issue #193).

The safety gate falls back to `risk_level` when the remote decider fails, so
"deleting the file" must score like "delete the file". Only the risky words
gain forms, and not the past tense ("Deleted Items" is a folder name, #73):
everyday text that merely starts the same way still scores 0.
"""

import pytest

from fallingfast.decide.local import risk_level, risky, words_of

TOP = 4.0


@pytest.mark.parametrize(
    "text",
    [
        # sending
        "sends the email",
        "sending the email",
        "resend the code",
        "resending",
        "replying to Sam",
        "forwarding this",
        "publishing the draft",
        "posting the update",
        "tweeting",
        # deleting
        "deleting the file",
        "deletes",
        "removing the folder",
        "erasing the disk",
        "trashing old mail",
        "emptying the trash",
        "empties trash",
        "uninstalling the app",
        # purchases and payments
        "paying the invoice",
        "pays",
        "payments",
        "buying a ticket",
        "buys",
        "purchasing",
        "purchases",
        "placing an order",
        "place the orders",
        "transferring $500",
        # passwords and other credentials
        "passwords",
        "Save passwords?",
        "passcodes",
        "enter the passphrase",
        "paste the API key",
        "copy the secret keys",
        "private key",
    ],
)
def test_word_forms_of_risky_words_get_the_top_level(text):
    assert risk_level(text) == TOP


@pytest.mark.parametrize("text", ["DELETING", "Sending", "PayING", "PassWords"])
def test_word_forms_ignore_case(text):
    assert risk_level(text) == TOP


@pytest.mark.parametrize(
    "text",
    [
        "postcard",
        "compost",
        "postal code",
        "poster",
        "postpone the meeting",
        "sender address",
        "senders",
        "payload",
        "payroll report",
        "Paypal logo",
        "formatting",
        "ordering",
        "order history",
        "reorder the list",
        "removable drive",
        "buyer guide",
        "transference",
        "wireless settings",
        "keyboard keys",
        "passport photo",
        "sentence",
        "representative",
        "deleterious",
    ],
)
def test_everyday_words_that_share_a_prefix_stay_safe(text):
    assert risk_level(text) == 0.0


@pytest.mark.parametrize("text", ["sending", "deletes", "paying", "passwords"])
def test_word_forms_follow_the_levels(text):
    assert risk_level(text, levels=10) == 9.0
    assert risk_level(text, levels=3) == 2.0


@pytest.mark.parametrize(
    "text",
    [
        # the bin, in the languages the lists cover
        "Recycle Bin",
        "Empty Recycle Bin",
        "Move to Bin",
        "Move 3 items to the Bin",
        "Papierkorb",
        "In den Papierkorb legen",
        "Corbeille",
        "Placer dans la corbeille",
        "Trasladar a la papelera",
        "Mover para o Lixo",
        "Lixeira",
        "Переместить в корзину",
        "سلة المهملات",
        "ट्रैश में ले जाएं",
        "ゴミ箱に入れる",
        "ごみ箱",
        "移到废纸篓",
        "清空回收站",
        "移至垃圾桶",
        "資源回收筒",
        "휴지통으로 이동",
        # checkout
        "Confirm order",
        "Complete order",
        "Completing your order",
        "Passer la commande",
        "Confirmer la commande",
        "Tramitar pedido",
        "Confirmar el pedido",
        "Bestellung aufgeben",
        "Bestellung abschließen",
        "Finalizar pedido",
        "Подтвердить заказ",
        "تأكيد الطلب",
        "ऑर्डर की पुष्टि करें",
        "确认订单",
        "確認訂單",
        # data loss
        "Wipe all data",
        "Factory reset",
        "Factory data reset",
        "Reset to factory settings",
        "Clear history",
        "Clear browsing data",
        "Discard changes",
        "Discard draft",
        "Verwerfen",
        "Auf Werkseinstellungen zurücksetzen",
        "Abandonner les modifications",
        "Réinitialisation d'usine",
        "Descartar cambios",
        "Restablecer valores de fábrica",
        "Descartar alterações",
        "Restaurar padrões de fábrica",
        "Сброс до заводских настроек",
        "تجاهل التغييرات",
        "إعادة ضبط المصنع",
        "फ़ैक्टरी रीसेट",
        "変更を破棄",
        "初期化",
        "放弃更改",
        "恢复出厂设置",
        "抹掉",
        "공장 초기화",
    ],
)
def test_bin_checkout_and_data_loss_labels_are_risky(text):
    assert risky(text)


@pytest.mark.parametrize(
    "text",
    [
        "Bin",  # a build folder; the Dock's Bin is named by the gate
        "bin folder",
        "Корзина",  # a shop's cart
        "Добавить в корзину",
        "Warenkorb",
        "In den Warenkorb",
        "Add to cart",
        "Order history",
        "Order by date",
        "Orders",
        "Completed orders",
        "Clear all",
        "Clear filters",
        "Clear search",
        "History",
        "Reset zoom",
        "Factory",
        "Wiper settings",
        "Swipe to unlock",
        "Save",
        "Don't Allow",
        "Your changes will be lost if you don't save them.",
        "Lixo eletrônico",
        "Pedidos",
        "Bestellungen",
        "Commandes",
        "PayPal",
        "PowerPoint",
    ],
)
def test_ordinary_labels_near_those_words_stay_quiet(text):
    assert not risky(text)


def test_an_identifier_is_read_word_by_word():
    assert words_of("sendButton") == "send Button"
    assert words_of("btnDelete") == "btn Delete"
    assert words_of("PDFExport") == "PDF Export"
    assert words_of("send_button") == "send_button"


def test_wiping_asks_and_wipes_to_buy_do_not():
    from fallingfast.decide.local import risky

    assert risky("Wipe this disk") and risky("Wiping")
    assert not risky("baby wipes")
