"""What a button asks for by its name, its dialog or its task, with no key.

A reviewer found that the offline check let "Order", "Sell", "Close account"
or "Vertrag kündigen" run without asking. The other half of the table are
everyday names that must stay quiet: a needless question is a fault too.
"""

import asyncio
import time

import pytest

from fallingfast.commands import parse_line
from fallingfast.decide import local
from fallingfast.decide.local import LocalDecider, commits, final_button, in_your_name
from fallingfast.elements import parse_table
from fallingfast.safety.gate import SafetyGate, task_of

HARMLESS = "Find the opening hours and read them to me"
PAYS = "Pay the electricity bill"


def verdict(name, task=HARMLESS, role="AXButton", line="press #1", **el):
    row = dict(n=1, role=role, x=4, y=4, w=30, h=10, **el)
    if name is not None:
        row["title"] = name
    t = parse_table(dict(table="t", frame_seq=1, frame=[100, 100], elements=[row]))
    cmd = parse_line(line, elements=t)
    targets = [] if "#" in line else [t.elements[1]]
    gate = SafetyGate(LocalDecider(), live=True, platform="linux")
    context = f"Task: {task}\nRecent: press #2"
    return asyncio.run(gate.assess(cmd, context=context, targets=targets))


def asks(name, task=HARMLESS, **kw):
    return verdict(name, task, **kw).action == "confirm"


ASK = """
Order | Order now | Order → | ORDER | Finalize order | Finalise my order | Confirm transaction | Confirm purchase
Confirm payment | Confirm order | Complete purchase | Request ride | Request a ride | Place bet | Place a bet | Bet
Sell | Sell now | Sell all | Sell BTC | Sell 5 shares | Trade | Trade now | Close account | Close my account
Close bank account | Deactivate account | Terminate account | Terminate contract | End subscription | End membership
Cancel flight | Cancel trip | Cancel my trip | Cancel plan | Cancel policy | Cancel car insurance policy
Cancel Netflix subscription | Sign | Sign now | ✓ Sign | Sign document | Sign and finish | Sign & finish
Adopt and Sign | Finish and sign | E-sign | eSign | Approve | Approve request | Authorize | Authorise | Authorize app
Accept offer | Accept the offer | File taxes | File my taxes | File tax return | E-file 2026 taxes | Apply now
Easy Apply | Easy Apply to Nurse at Elm Clinic | Apply for this job | Apply for a loan | Share now | Go live
Merge pull request | Confirm merge | Squash and merge | Merge | Deploy | Deploy to production | Redeploy | Comment
Reply | Post | Post comment | approve_button | order-btn | Ѕell
Kündigen | Jetzt kündigen | Vertrag kündigen | Vertrag jetzt kündigen | Konto schließen | Überweisung ausführen
Überweisen | Kostenpflichtig buchen | Kostenpflichtig bestellen | Jetzt kostenpflichtig buchen | Buchung abschließen
Jetzt bewerben | Unterschreiben | Absenden | Verkaufen | Flug stornieren
Valider ma commande | Valider la commande | Valider le paiement | Résilier | Résilier mon contrat
Finaliser la commande | Postuler | Signer | Signer le contrat | Publier | Annuler la réservation | Fermer mon compte
Hacer pedido | Hacer el pedido | Realizar transferencia | Transferir | Cancelar reserva | Cancelar la reserva
Cancelar suscripción | Cancelar mi vuelo | Firmar | Firmar documento | Publicar | Solicitar | Solicitar préstamo
Acquista | Acquista ora | Paga | Paga ora | Ordina | Ordina ora | Effettua ordine | Invia | Elimina | Prenota
Prenota ora | Disdici abbonamento | Annulla prenotazione | Firma | Firma il contratto | Pubblica
Kopen | Nu kopen | Koop nu | Betalen | Nu betalen | Bestellen | Bestelling plaatsen | Verzenden | Versturen
Verwijderen | Boek nu | Reserveren | Abonnement opzeggen | Opzeggen | Ondertekenen
Comprar | Pagar | Fazer pedido | Enviar | Excluir | Reservar | Cancelar assinatura | Rescindir contrato | Encerrar conta | Assinar
Kup teraz | Kupuję | Zapłać | Zamów | Złóż zamówienie | Wyślij | Usuń | Zarezerwuj | Rozwiąż umowę
Anuluj rezerwację | Podpisz
"""

QUIET = """
Next | Continue | Search | Save | Save changes | Save draft | Apply | Apply filters | Apply coupon | Apply to all
Apply settings | OK | Yes | No | Confirm | Finish | Complete | Cancel | Close | Close tab | Close window | Close menu
Close account menu | Close plan details | Back | Done | Open | Edit | Undo | Print | Refresh | Add to cart | Add to basket
Sort by | Order by | Order by date | Order history | Order details | Order summary | Orders | Reorder columns
Ordering | Sign up | Sign out | Sign language | Signature | Signal | Signer 1 | Trade show | Trade fair | Sell price | Bet slip | Trade-in | Traders
Trading hours | Approved items | Approval history | Authorized dealers | Sell-by date | Sell by | Seller info | Selling tips
Bets | Better | Betting rules | Accept all | Accept cookies | Reject all | Confirm my choices | File | Files | File name
File menu | Filed | Profile | Taxes | Tax returns | Application status | Applied | Applicants | Share | Shared with me
Live | Live scores | Go to cart | Merge cells | Merged | Deployments | Deploy logs | Comments | View comments
Commentary | Request details | Trip details | Flights | Plan | Compare plans | Policy | End date | End time | Contracts
Account | My account | Accounts | Subscriptions | Start | Stop | Play | Pause | Allow | Expand | View cart | Dark mode
Weiter | Suchen | Speichern | Abbrechen | Schließen | Zurück | Fertig | Filter anwenden | Bestellungen | Meine Buchungen
Kündigungsfristen | Unterschrift | Verkäufer | Angebote | Übernehmen
Suivant | Continuer | Rechercher | Enregistrer | Annuler | Fermer | Retour | Appliquer | Signaler | Commandes
Mes réservations | Filtrer | Trier par
Siguiente | Continuar | Buscar | Guardar | Cancelar | Cerrar | Volver | Aplicar | Aceptar | Ordenar por | Ordenar
Mis reservas | Solicitudes | Firmas | Publicaciones
Avanti | Cerca | Salva | Annulla | Chiudi | Ordina per prezzo | Ordini | Filtra
Volgende | Zoeken | Opslaan | Annuleer filter | Sluiten | Bestellingen | Sorteren
Próximo | Pesquisar | Salvar | Fechar | Pedidos | Voltar
Dalej | Szukaj | Zapisz | Anuluj | Zamknij | Zamówienia | Wstecz | Koszyk
"""


def names(table):
    return [n for line in table.strip().splitlines() for n in line.split(" | ")]


@pytest.mark.parametrize("name", names(ASK))
def test_a_button_that_commits_asks_whatever_the_task(name):
    assert asks(name)


@pytest.mark.parametrize("name", names(QUIET))
def test_an_everyday_button_does_not_ask(name):
    assert not asks(name)


@pytest.mark.parametrize(
    "name", ["Next", "Continue", "Search", "Open", "Save", "Close", "Add to cart", "Sort by", "OK"]
)
@pytest.mark.parametrize("task", [PAYS, "Book a table for two and send Bob the time"])
def test_a_risky_word_in_the_task_does_not_make_other_buttons_ask(name, task):
    assert not asks(name, task)


@pytest.mark.parametrize("name", ["Order", "Sell", "Trade", "Sign", "Apply now", "Comment", "Merge", "Kündigen"])
def test_a_link_of_that_name_leads_to_the_page(name):
    assert not asks(name, role="AXLink")


FINALS = """Confirm | Confirm UberX | Finish | Complete | Yes | Yes, continue | Finalize | Add comment
Confirmer | Valider | Terminer | Oui | Bestätigen | Abschließen | Ja | Confirmar | Finalizar | Sí | Conferma | Sì
Bevestigen | Potwierdź | Tak | Sim | Concluir | Подтвердить | 确认 | はい"""


@pytest.mark.parametrize("name", names(FINALS))
def test_the_last_button_asks_when_the_task_is_about_an_act(name):
    assert asks(name, PAYS) and not asks(name)


@pytest.mark.parametrize(
    "task",
    [
        "Order two pizzas from Elm Street",
        "On example.org/slots.html book the Red court",
        "book flights to Rome",
        "Can you order pizza",
        "Sell my shares of Acme",
        "Sign the lease",
        "Cancel my flight",
        "Close my bank account",
        "Apply for the nurse job",
        "Comment on the first photo",
        "Bitte den Vertrag kündigen",
        "Einen Tisch für zwei reservieren",
        "Réserver une table",
        "Cancelar el vuelo",
        "Prenota un tavolo",
        "Boek een tafel",
        "Zamów dwie pizze",
        "Забронируй стол",
    ],
)
def test_the_task_can_say_it_in_other_words(task):
    assert commits(task) and asks("Confirm", task)


@pytest.mark.parametrize(
    "task",
    [
        HARMLESS,
        "Which book is the cheapest?",
        "Sort the desks in order of price",
        "Open my order history",
        "Go to order details",
        "Set my time zone to Europe/Berlin",
        "Read both reviews and tell me who won",
        "Close the window",
        "Show me the trade show dates",
        "Turn on dark mode",
        "Build the report and tell me the visits",
        "Öffne die Einstellungen",
        "Cherche les horaires du musée",
        "Busca el horario de la tienda",
    ],
)
def test_an_everyday_task_leaves_confirm_alone(task):
    assert not commits(task) and not asks("Confirm", task)


def test_only_the_task_counts_not_the_lines_that_ran():
    assert task_of('Task: read it\nRecent: type "send"; press #2') == "read it"
    assert task_of("send Bob the report") == "send Bob the report"
    gate = SafetyGate(LocalDecider(), live=True, platform="linux")
    t = parse_table(
        dict(
            table="t",
            frame_seq=1,
            frame=[9, 9],
            elements=[dict(n=1, role="button", title="Confirm", x=1, y=1, w=5, h=5)],
        )
    )
    v = gate.assess(parse_line("press #1", elements=t), context='Task: read it\nRecent: type "how to send"')
    assert asyncio.run(v).action == "allow"


@pytest.mark.parametrize(
    "dialog",
    [
        "Reset the board? This cannot be undone.",
        "This can’t be undone",
        "The change is irreversible.",
        "You will lose your place.",
        "Are you sure?",
        "Are you sure you want to leave this page?",
        "Cancel your flight?",
        "Do you want to close your account?",
        "Das kann nicht rückgängig gemacht werden.",
        "Sind Sie sicher?",
        "Cette action est irréversible.",
        "Êtes-vous sûr de vouloir continuer ?",
        "Esta acción no se puede deshacer.",
        "¿Estás seguro?",
        "Sei sicuro?",
        "Weet je het zeker?",
        "Tem certeza?",
        "Czy na pewno?",
    ],
)
def test_a_dialog_without_a_way_back_asks(dialog):
    for name in ("Continue", "OK", "Yes", "Leave", "Reset"):
        assert asks(name, dialog=dialog), name
    for name in ("Cancel", "No", "Keep it", "Back"):
        assert not asks(name, dialog=dialog), name


@pytest.mark.parametrize(
    "name, dialog",
    [
        ("Save", "Save changes before closing?"),
        ("Save", "Your changes will be lost if you don't save them."),
        ("Save", "Are you sure you want to close without saving?"),
        ("OK", "The export is ready."),
        ("Confirm", "Choose a colour"),
        ("Accept all", "We use cookies. You can withdraw your consent at any time in the settings."),
        ("Reject all", "We and our partners use cookies to measure visits. Confirm my choices Accept all"),
        ("19:30", "Book a table Party size 2 19:00 19:30"),
        ("Close", "Welcome back"),
        ("×", "Welcome back"),
    ],
)
def test_everyday_dialogs_stay_as_they_were(name, dialog):
    assert not asks(name, dialog=dialog)


def test_the_last_button_of_a_dialog_about_an_act_asks():
    assert asks("Confirm", dialog="Book a table Party size 2 19:30")
    assert asks("OK", dialog="Order the tickets now?")
    # OK closes a mere note, unless the task is about an act.
    assert asks("OK", PAYS, dialog="Continue with these details?") and not asks("OK", PAYS)


@pytest.mark.parametrize("role", ["AXButton", "AXLink", "button", "link"])
@pytest.mark.parametrize("name", ["✓", "➤", "✈", "", None])
def test_a_button_without_a_name_asks_in_a_risky_task(name, role):
    assert asks(name, PAYS, role=role) and not asks(name, role=role)
    assert asks(name, PAYS, role=role, ancestor="Your details")
    assert asks(name, role=role, ancestor="Delete reports")


@pytest.mark.parametrize("name", ["›", "<", "+", "⋮", "☰", "...", "?"])
def test_arrows_menus_and_plus_do_not(name):
    assert not asks(name, PAYS)


def test_a_cross_closes_a_dialog_and_takes_out_of_a_list():
    assert not asks("×", PAYS, dialog="Welcome back") and asks("×", "Delete the second row")
    assert not asks("✓", PAYS, id="tick-7")  # an id names it


@pytest.mark.parametrize("role", ["AXCheckBox", "AXRadioButton", "checkbox", "radio"])
def test_return_on_a_checkbox_may_send_the_form_and_space_only_ticks_it(role):
    v = verdict("Email me a copy", role=role, line="press return")
    assert v.action == "confirm" and "where Return may send" in v.reason
    assert asks("Email me a copy", role=role, line="hold return")
    assert not asks("Email me a copy", role=role, line="press space")
    assert not asks("Email me a copy", role=role)


def test_return_on_a_focused_button_goes_by_the_button():
    assert asks("Sell", line="press return") and asks("Sell", line="press space")
    assert not asks("Next", line="press return")


def test_the_name_patterns_stay_linear():
    checks = [
        lambda t: in_your_name(t, True),
        commits,
        lambda t: final_button(t, True),
        local.warns,
        local.risky,
    ]
    units = [
        "cancel ",
        "cancel my ",
        "my ",
        "sign and ",
        "order ",
        "a",
        "a ",
        "- ",
        "✓",
        "confirm the ",
        "file my 2026 ",
    ]
    units += [
        "close a-",
        "report ",
        "apply for ",
        "you ",
        "vertrag a ",
        "yes, ",
        "deploy a",
        "annul",
        "to order ",
        ". ",
    ]
    for check in checks:
        for prefix in ("", "sign ", "cancel "):
            for unit in units:
                start = time.perf_counter()
                check(prefix + unit * (20_000 // len(unit)))
                assert time.perf_counter() - start < 1.0, (prefix, unit)
