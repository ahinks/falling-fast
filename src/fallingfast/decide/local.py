"""Offline heuristic decider. No network, instant, deliberately conservative.

Used as the fallback when no decider key is configured and inside the safety
gate when a remote decider times out.
"""

from __future__ import annotations

import re
import unicodedata
import time
from typing import Sequence

from ..types import Frame
from .base import Answer, Question

# Irreversible, high-risk actions only: sending (a form submit sends what was
# typed), deleting, paying, credentials (signing in sends them), leaving a
# list or a plan. Each word with the forms an instruction or a button uses
# (the -s, -ing and noun forms: "deleting", "sending", "payments",
# "passwords"), spelled out so a longer word that merely starts the same way
# ("postcard", "payload", "deleterious", "spending") never matches. Past
# participles stay out: they name folders and states ("Deleted Items",
# "Paid"), not actions ("sent" and "trash" were already listed).
RISKY = re.compile(
    r"\b(send(?:s|ing)?|sent|submit(?:s|ting)?|submissions?|repl(?:y|ies|ying)|forward(?:s|ing)?|"
    r"publish(?:es|ing)?|post(?:s|ing)?|tweet(?:s|ing)?|delet(?:e|es|ing|ions?)|remov(?:e|es|ing|al)|"
    r"eras(?:e|es|ing|ure)|trash(?:es|ing)?|empty(?:ing)?\s+(?:the\s+)?trash|permanently|"
    r"uninstall(?:s|ing)?|format|rm\s+-rf|drop\s+table|buy(?:s|ing)?|purchas(?:e|es|ing)|pay(?:s|ing)?|"
    r"payments?|checkout|plac(?:e|es|ing)\s+(?:an?\s+|the\s+|your\s+)?orders?|order\s+now|transfer(?:s|ring)?|"
    r"wires?|passwords?|passcodes?|passphrases?|credentials?|(?:api|secret|private)\s+keys?|"
    r"unsubscrib(?:e|es|ing)|sign(?:s|ing)?[\s-]*in|log(?:s|ging)?[\s-]*in|logins?|resend(?:s|ing)?|"
    r"cancel(?:s|ing|ling)?\s+(?:my\s+|the\s+|your\s+)?(?:subscriptions?|membership|plan|account|order)|"
    r"(?:confirm|complet)(?:e|es|ing|s)?\s+(?:my\s+|the\s+|your\s+)?order|"
    r"recycle\s+bin|mov(?:e|es|ing)\s+(?:\w+\s+){0,3}(?:to|into)\s+(?:the\s+)?bin|"
    r"wip(?:e|ing)|factory\s+(?:data\s+)?reset|reset\s+to\s+factory|"
    r"clear(?:s|ing)?\s+(?:\w+\s+){0,2}(?:history|data)|"
    r"discard(?:s|ing)?\s+(?:all\s+|my\s+|the\s+|your\s+)?(?:changes|drafts?))\b",
    re.I,
)
# Taking on a cost without the word "pay" (idea from ThinkFlowLab/openSkydive):
# a subscription, a trial that turns into one, a donation, or a button that
# commits to a price. A price alone is a product to look at, not a purchase,
# and "add to cart" can be undone.
COSTS = re.compile(
    r"\b(?:subscrib(?:e|es|ing)|donat(?:e|es|ing|ions?)|upgrad(?:e|es|ing)|renew(?:s|ing|al)?|"
    r"(?:start|begin|try|get|claim)\b[^\n]{0,24}\btrial|(?:place|raise)\s+(?:a\s+|my\s+|your\s+)?bid|"
    r"add\s+funds|top[\s-]*up)\b|"
    r"\b(?:confirm|continue|proceed|book|reserve|rent|expedite|join|unlock|activate|agree|accept|start|tip|get)\b"
    r"[^\n]{0,40}(?:[$€£¥₹₩]\s?\d|\b\d[\d.,]{0,12}\s?(?:[€£¥₹₩]|(?:usd|eur|gbp|chf|cad|aud|kr)\b))",
    re.I,
)
# Names of controls that act in the user's name without a word of RISKY:
# reporting somebody, leaving a group, calling off a booking. Read from the
# start of the name, so what a control is about does not count.
_THEIRS = r"(?:(?:my|your|the|this|an?|all)\s+)*"
# "Close account menu" shows or hides something about an account.
_ABOUT = r"(?!\s+(?:menu|panel|details?|settings|list|switcher|picker|page|tab|dialog|pop-?up|window|view|info|summary|options)\b)"
# A verb with what it acts on. Said in the middle of a dialog they mean the same.
_ACTS = (
    rf"(?:confirm|complete|finish|make|request|schedule|cancel|change)\s+{_THEIRS}"
    r"(?:bookings?|reservations?|appointments?|visits?|registrations?|membership|enrol?lment)\b|"
    rf"(?:confirm|complete|finish|finali[sz]e|authori[sz]e|approve|execute|accept|request|place)\s+{_THEIRS}"
    r"(?:transactions?|purchases?|payments?|orders?|trades?|sales?|transfers?|withdrawals?|bets?|wagers?|bids?|"
    r"rides?|trips?|flights?|offers?|cancell?ations?|deletion|closure|termination|deactivation|merge)\b|"
    rf"(?:close|deactivate|terminate|end|stop|cancel)\s+{_THEIRS}"
    r"(?:(?!(?:and|or|to|in|for|about|view)\b)[\w-]+\s+){0,2}"
    r"(?:accounts?|subscriptions?|memberships?|contracts?|policy|policies|plans?|insurance|leases?|flights?|trips?|"
    rf"rides?|tickets?|deliver(?:y|ies)|meetings?)\b{_ABOUT}|"
    rf"(?:e-?)?file\s+{_THEIRS}(?:(?:federal|state|income|\d{{4}})\s+){{0,3}}(?:tax(?:es)?(?:\s+returns?)?|returns?)$|"
    rf"file\s+{_THEIRS}(?:claims?|complaints?|petitions?|appeals?)$|"
    r"(?:squash\s+and\s+|rebase\s+and\s+)?merge\s+(?:pull|merge)\s+request\b|(?:squash|rebase)\s+and\s+merge\b|"
    r"report\b.{0,60}\b(?:spam|abuse|fraud|scam|phishing|junk)\b|"
    rf"report\s+{_THEIRS}(?:users?|accounts?|posts?|comments?|reviews?|messages?|ads?|sellers?|listings?|profiles?)$|"
    r"mark\b.{0,30}\bas\s+(?:spam|junk|phishing)\b|"
    rf"block\s+{_THEIRS}(?:users?|senders?|contacts?|accounts?|callers?)\b|"
    rf"(?:accept|decline)\s+{_THEIRS}invit(?:ation|e)s?\b|"
    rf"leave\s+{_THEIRS}(?:groups?|teams?|organi[sz]ations?|servers?|channels?|workspaces?)\b|"
    r"make\s+(?:\w+\s+)?public\b|"
    # de (casefolded: ss for ß)
    r"(?:vertrag|abo|abonnement|mitgliedschaft|konto|versicherung|tarif)\s+(?:\w+\s+)?(?:kündigen|beenden|schliessen|auflösen)\b|"
    r"(?:kündigung|buchung|reservierung|bestellung|kauf|auftrag|termin|reise|flug|überweisung|transaktion|stornierung)\s+"
    r"(?:\w+\s+)?(?:abschliessen|bestätigen|ausführen|freigeben|stornieren|absagen|erteilen)\b|angebot\s+annehmen\b|"
    # fr
    r"(?:valider|confirmer|finaliser|terminer|effectuer|annuler|résilier)\s+(?:(?:ma|mon|mes|la|le|les|votre|vos|un|une)\s+|l['’])?"
    r"(?:commande|paiement|achats?|réservation|virement|transaction|panier|rendez-vous|annulation|résiliation|vol|voyage|"
    r"billets?|abonnement|contrat|assurance|inscription)\b|"
    r"(?:clôturer|fermer|supprimer)\s+(?:mon|le|votre)\s+compte\b|accepter\s+l['’]offre\b|"
    # es, pt
    r"(?:hacer|realizar|confirmar|finalizar|completar|concluir|fazer|efetuar|cancelar|anular)\s+"
    r"(?:(?:la|el|mi|mis|tu|su|un|una|a|o|minha|meu|sua|seu|uma|um)\s+)?"
    r"(?:pedidos?|transferencia|transferência|compra|pago|pagamento|reservas?|cita|viaje|viagem|vuelo|voo|transacción|"
    r"transação|operación|cancelación|cancelamento|suscripción|assinatura|inscripción|inscrição|contrato|póliza|plan|"
    r"plano|cuenta|conta|consulta)\b|"
    r"(?:cerrar|encerrar|fechar)\s+(?:(?:mi|la|tu|su|minha|a|sua)\s+)?(?:cuenta|conta)\b|dar\s+de\s+baja\b|"
    r"(?:aceptar|aceitar)\s+(?:la\s+|a\s+)?oferta\b|rescindir\s+(?:(?:el|o)\s+)?contrato\b|"
    # it
    r"(?:effettua|conferma|completa|concludi|annulla|disdici)\s+(?:(?:il|la|lo|un|una|mio|mia)\s+|l['’])?"
    r"(?:ordine|acquisto|pagamento|bonifico|prenotazione|abbonamento|contratto|volo|viaggio|iscrizione|appuntamento)\b|"
    r"chiudi\s+(?:il\s+(?:mio\s+)?)?(?:account|conto)\b|"
    # nl
    r"(?:bestelling|boeking|reservering|aankoop|betaling|overboeking|afspraak|vlucht|reis|abonnement|contract|"
    r"lidmaatschap|account|rekening|verzekering)\s+"
    r"(?:plaatsen|bevestigen|afronden|voltooien|annuleren|opzeggen|beëindigen|sluiten|uitvoeren)\b|"
    # pl
    r"(?:złóż|potwierdź|sfinalizuj|anuluj|odwołaj)\s+(?:moje\s+|moją\s+)?"
    r"(?:zamówienie|płatność|zakup|rezerwację|przelew|subskrypcję|lot|podróż|wizytę|transakcję)\b|"
    r"(?:wykonaj|zleć)\s+przelew\b|(?:rozwiąż|wypowiedz)\s+umowę\b|zamknij\s+(?:moje\s+)?konto\b"
)
IN_YOUR_NAME = re.compile(rf"^(?:{_ACTS}|(?:vote|enrol?l|redeem|withdraw)\b)", re.I)
ACTS_IN_TEXT = re.compile(rf"\b(?:{_ACTS})", re.I)
# A button only: a link of that name leads to the page where it is done, and
# "Book 2" or "Book review" is something to read.
BOOKS = re.compile(
    r"^(?:book|reserve|buchen|jetzt buchen|reservieren|réserver|reservar|prenota|prenotare|"
    r"boek nu|nu boeken|boeken|reserveren|reserveer|agendar|zarezerwuj|rezerwuj)\b"
    r"(?!\s+(?:\d{1,4}$|review|title|club|details?|info|cover|list|shop|store|page|view))",
    re.I,
)
# More names that only a button acts under: a link "Sell" or "Apply now" leads
# to the page where it is done. The whole name, since "Order by date", "Trade
# show" and "Sign in" are something else.
COMMITS = re.compile(
    r"^(?:order(?:\s+(?:now|this|it|\d{1,3}\s+items?|for\s+(?:delivery|pick-?up)))?|"
    r"(?:sell|trade|bet|invest)(?:\s+(?:now|all|it|max|everything|shares|stocks?|\$?\d[\d.,%]*(?:\s+\w+){0,2}|"
    r"(?!(?:in|by|on|off|to|or|and|price|side|show|fair|page|items?|list|slip|tips|info|tab|wall|log)$)[a-z]{2,5}))?|"
    # sign, but not in, up, out or off
    r"(?:(?:adopt|agree|accept|finish|complete|review|confirm)\s+(?:and|&)\s+|click\s+to\s+)?(?:e-?)?sign"
    rf"(?:\s+(?:now|here|electronically|(?:and|&|with)\s.{{1,40}}|{_THEIRS}"
    r"(?:documents?|contracts?|agreements?|leases?|forms?|petitions?|messages?|transactions?|requests?)))?|"
    r"(?:approve|authori[sz]e)(?:\s.{1,60})?|"
    r"(?:easy|quick|1-click|one-click)\s+apply(?:\s.{1,80})?|apply\s+(?:now|today)|"
    r"apply\s+for\s+(?!all\b|every|selected|selection|this\s+(?:page|folder|session)).{1,80}|"
    r"apply\s+to\s+(?:this\s+|the\s+)?(?:job|position|role|program(?:me)?)|apply\s+with\s+(?:linkedin|indeed|xing|resume|cv)|"
    r"share\s+(?:now|publicly|to\s+(?:feed|story|timeline|everyone))|go\s+live(?:\s+now)?|start\s+(?:live\s*)?stream(?:ing)?|"
    r"merge|confirm\s+(?:(?:squash|rebase)\s+and\s+)?merge|"
    r"(?:re)?deploy(?!\s+(?:logs?|history|status|settings|previews?|keys?|details?|docs?)\b)(?:\s.{1,60})?|"
    r"promote\s+to\s+production|comment|"
    # de
    r"(?:jetzt\s+|hier\s+)?(?:kündigen|bewerben|stornieren|unterschreiben|signieren|verkaufen|genehmigen)|"
    r"(?:jetzt\s+)?(?:(?:kosten|zahlungs|gebühren)pflichtig|verbindlich)\s.{1,40}|"
    # fr
    r"(?:résilier|postuler|candidater|vendre|approuver|signer)(?:\s+(?:maintenant|ici|(?:et|le|la|mon|ma)\s.{1,40}))?|"
    # es, pt
    r"(?:firmar|solicitar|postular|autorizar|aprobar|aprovar|contratar)(?:\s.{1,40})?|(?:vender|apostar|pedir|postar|encomendar)(?:\s+(?:ahora|agora|ya|já))?|"
    r"candidatar(?:-se)?|postularse|"
    # it
    r"ordina(?:\s+ora|\s+e\s+paga)?|cancella|disdici|firma(?:re|\s+(?:ora|qui|e\s.{1,40}|il\s.{1,40}))?|candidati(?:\s+ora)?|vendi(?:\s+ora)?|"
    r"approva|autorizza|"
    # nl
    r"(?:nu\s+)?(?:opzeggen|annuleren|ondertekenen|onderteken|solliciteren|solliciteer|verkopen|overmaken|goedkeuren|plaatsen|aanvragen)(?:\s+nu)?|"
    # pl
    r"(?:podpisz|aplikuj|sprzedaj|zatwierdź|zrezygnuj)(?:\s+(?:teraz|i\s.{1,40}|umowę|dokument))?)$",
    re.I,
)
# The last button of anything at all. Its name says nothing, so it asks when
# the task or its dialog is about an act (`commits`), and not otherwise.
FINAL = re.compile(
    r"^(?:confirm(?!\s+(?:my\s+|your\s+)?(?:choices?|preferences|settings|cookies?|consent|location|region|language|age)\b)(?:\s.{1,60})?|"
    r"finish(?:\s+(?:up|now))?|complete(?:\s+now)?|finali[sz]e|yes(?:[\s,]+.{1,40})?|(?:add|leave)\s+(?:a\s+)?comment|"
    r"bestätigen|abschliessen|fertigstellen|ja(?:[\s,]+.{1,40})?|"
    r"confirmer|valider|finaliser|terminer|oui(?:[\s,]+.{1,40})?|"
    r"confirmar|finalizar|completar|terminar|concluir|s[íi](?:,\s.{1,40})?|sim(?:,\s.{1,40})?|"
    r"conferma|completa|concludi|termina|sì(?:,\s.{1,40})?|bevestigen|bevestig|voltooien|afronden|"
    r"potwierdź|zakończ|tak(?:,\s.{1,40})?|подтвердить|завершить|да|تأكيد|نعم|पुष्टि करें|हाँ|确认|確認|是|はい|完了|예|완료)$",
    re.I,
)
# OK also closes a mere note, so it needs a dialog around it.
OK = re.compile(r"^(?:ok|okay|proceed|aceptar|确定|確定|확인)$", re.I)
# A dialog that says what it does cannot be taken back, or makes sure.
WARNS = re.compile(
    r"\b(?:(?:cannot|can['’]?t|can not) be (?:undone|reversed|recovered|restored|taken back)|irreversibl[ey]|irrevocabl[ey]|"
    r"you(?:['’]ll| will) lose|will be lost|are you (?:really |absolutely )?sure|"
    r"nicht (?:mehr )?(?:rückgängig|widerrufen|wiederhergestellt)|unwiderruflich|endgültig|dauerhaft|unwiederbringlich|"
    r"(?:sind sie|bist du)(?: sich| dir)?(?: wirklich)? sicher|geh(?:en|t) verloren|verlieren sie|verlierst du|"
    r"irréversible|définitivement|(?:pas|plus|pourra|pourrez) être (?:annulée?s?|récupérée?s?)|"
    r"[êe]tes[- ]vous (?:vraiment )?s[ûu]re?s?|es[- ]tu s[ûu]re?|vous (?:perdrez|allez perdre)|"
    r"no se (?:puede|podrá) deshacer|permanentemente|de forma permanente|definitivamente|est[áa]s? segur[oa]|perder[áa]s?|"
    r"non (?:può|potrà) essere annullat[oa]|irreversibile|sei sicur[oa]|perderai|"
    r"niet ongedaan|onherroepelijk|definitief|weet (?:je|u) (?:het )?zeker|"
    r"não (?:pode|poderá) ser desfeit[oa]|irreversível|tem certeza|"
    r"nie można (?:tego )?cofnąć|nieodwracaln\w{1,3}|trwale|czy na pewno|utracisz)\b",
    re.I,
)
# In such a dialog the button that keeps the work is no loss.
SAVES = re.compile(r"^(?:save|speichern|sichern|enregistrer|guardar|salvar|salva|opslaan|zapisz)\b", re.I)
# What a task, or the text of a dialog, says when it is about one of these
# acts: "order two pizzas", "sell my shares", "den Vertrag kündigen". Only
# FINAL, OK and buttons without a name are asked about because of it.
_TASK = re.compile(
    r"\b(?:(?:book|order|reserve|sell|trade|sign|rent|hire|schedule|bet|cancel|approve|authori[sz]e|merge)\s+"
    r"(?:me|us|it|this|that|these|a|an|the|my|our|your|all|some|one|two|three|\d+)\b|"
    r"apply\s+for|go\s+live|(?:re)?deploy|invest|(?:add|write|leave)\s+(?:a|the|my)\s+comment|comment\s+on|rsvp|vote|withdraw|enrol?l|redeem|"
    r"close\s+(?:my|the|your|our)\s+(?:\w+\s+)?account|"
    r"buchen?|reservier\w*|bestell\w*|kündig\w*|stornier\w*|verkauf\w*|kauf\w*|unterschreib\w*|bewirb|bewerben|bewerbung|überweis\w*|"
    r"réserv\w*|command(?:e|er|ez)|résili\w*|annul\w*|signe[rz]?|postul\w*|vendre|vends|"
    r"reservar?|reserva|cancelar?|cancela|anular?|vender?|vende|firmar?|solicit\w*|pide|pedir|apuesta|apostar|inscr\w+|"
    r"prenot\w*|ordina(?:re|mi)?|disdi\w*|vendi|acquist\w*|"
    r"boek(?:en)?|reserveer|reserveren|bestel\w*|annuleer|annuleren|opzeggen|onderteken\w*|verkoop|verkopen|solliciteer|"
    r"peça|encomend\w*|agende|agendar|zamów\w*|zarezerw\w*|anuluj\w*|podpis\w*|sprzedaj|sprzedać|wypowiedz|aplikuj|"
    r"забронир\w*|закажи|отмени(?:ть)?|продай|подпиши)\b|"
    r"(?:^|[.,;:!?]\s*|\b(?:and|then|please|to|you)\s+)(?:order|book|reserve|sell|trade|sign|rent|hire|cancel|approve)"
    r"(?!\s+(?:in|up|out|off|by|on|of|is|are|and|or|from|history|details?|summary|numbers?|status|list|page|date|review|title|"
    r"language|show|shows|shop|store|club|form|desk)\b)\s+\w",
    re.I,
)
# Button names that back out of a dialog. A button in a dialog whose text is
# risky ("Delete Report 12? This cannot be undone.") asks unless it is one of
# these; a name that is itself risky ("Cancel subscription") still asks.
BACKS_OUT = re.compile(
    r"^(cancel|no|not now|don['’]?t\b.*|keep\b.*|close|back|dismiss|never mind|"
    r"cancelar|cerrar|no|annuler|fermer|non|abbrechen|schließen|nein|fechar|não|"
    r"отмена|отменить|закрыть|нет|إلغاء|الغاء|إغلاق|اغلاق|لا|रद्द करें|रद्द|बंद करें|नहीं|"
    r"取消|关闭|關閉|否|キャンセル|閉じる|いいえ|취소|닫기|아니요|아니오)$",
    re.I,
)
# A dialog's button that throws the changes away. The whole label only: "if
# you don't save them" is the text of the dialog, whose Save must not ask.
NOT_SAVING = re.compile(
    r"^(don['’]?t save|do not save|nicht (speichern|sichern)|no (guardar|salvar)|ne pas enregistrer|"
    r"não (salvar|guardar)|не сохранять|保存しない|不保存|不儲存|不存储|저장 안 함|عدم الحفظ|सहेजें नहीं)$",
    re.I,
)
MILD = re.compile(r"\b(save|download|install|accept|allow|share|invite|reply|forward|close|quit)\b", re.I)
IMPERATIVE = re.compile(
    r"\b(open|search|click|go to|find|show|type|scroll|close|play|send|write|move|start|stop|"
    r"can you|could you|please|help me|let'?s|falling ?fast)\b",
    re.I,
)


# The same two lists in the languages the docs cover (es, fr, de, pt, ru with
# word boundaries; ar, hi, zh, ja, ko as plain substrings, since their words
# are not split by \b). More risk words only ever ask for more confirmations.
_RISKY_WORDS = (
    "envía|enviar|envia|manda|mandar|borra|borrar|elimina|eliminar|compra|comprar|paga|pagar|publica|publicar|"
    "papelera|tramitar (?:el )?pedido|confirmar (?:el )?pedido|finalizar (?:el )?pedido|descartar (?:los )?cambios|"
    "restablecimiento de fábrica|valores de fábrica|"
    "transfiere|transferir|suprimir|pago|contraseña|iniciar sesión|darse de baja|darme de baja|"
    "suscribirse|suscribirme|suscríbete|donar|cancelar (?:la )?suscripción|realizar pedido|enviando|envío|envíos|eliminando|eliminación|borrando|"
    "pagando|pagos|comprando|contraseñas|suprime|suprimiendo|"  # es
    "corbeille|passer (?:la |ma )?commande|confirmer la commande|abandonner les modifications|"
    "ignorer les modifications|réinitialisation d'usine|paramètres d'usine|"
    "envoie|envoyer|supprime|supprimer|efface|effacer|achète|acheter|paie|paye|payer|publie|publier|transfère|"
    "transférer|virement|soumettre|retirer|paiement|mot de passe|se connecter|connexion|se désabonner|"
    "s'abonner|abonnez-vous|faire un don|désabonner|se désinscrire|désinscrire|commander|valider la commande|envoyez|envoyant|envoi|supprimez|"
    "supprimant|suppression|payez|payant|paiements|achetez|achat|effacez|publiez|soumettez|mots de passe|"
    "connectez-vous|désabonnez-vous|"  # fr
    "papierkorb|bestellung (?:aufgeben|abschlie(?:ß|ss)en|bestätigen)|verwerfen|werkseinstellungen|"
    "sende|senden|schick|schicke|schicken|lösche|löschen|kaufe|kaufen|bezahle|bezahlen|zahle|zahlen|"
    "veröffentliche|veröffentlichen|überweise|überweisen|absenden|abschicken|einreichen|entfernen|"
    "abonnieren|abonniere|spenden|verlängern|zahlung|passwort|kennwort|anmelden|einloggen|abbestellen|bestellen|zahlungspflichtig bestellen|"
    "sendet|versenden|versende|verschicken|löscht|löschung|kauft|kauf|bezahlung|zahlungen|passwörter|"
    "kennwörter|entferne|anmeldung|"  # de
    "lixeira|para o lixo|confirmar pedido|concluir pedido|finalizar pedido|descartar (?:as )?alterações|"
    "padrões de fábrica|configurações de fábrica|redefinição de fábrica|"
    "envie|apague|apagar|exclua|excluir|compre|pague|publique|transfira|senha|pagamento|"
    "finalizar compra|assinar|assine|doar|cancelar inscrição|enviando|envio|excluindo|exclusão|apagando|pagando|pagamentos|"
    "comprando|senhas|remover|removendo|"  # pt
    "отправь|отправить|удали|удалить|купи|купить|оплати|оплатить|опубликуй|опубликовать|переведи|перевести|"
    "подписаться|оформить подписку|пожертвовать|отправка|удаление|стереть|оплата|пароль|войти|вход|отписаться|заказать|оформить заказ|"
    "переместить в корзину|поместить в корзину|подтвердить заказ|до заводских настроек|"
    "отправки|отправляю|отправлять|отправляет|отправьте|удаления|удаляю|удалять|удаляет|удалите|оплаты|"
    "оплачиваю|оплатите|покупка|покупки|купите|пароли|пароля|паролем|войдите|отпишитесь|отписка|"  # ru
    "acquista|acquistare|pagare|invia|inviare|spedisci|eliminare|pubblica|pubblicare|trasferisci|abbonati|"  # it
    "kopen|koop|betalen|betaal|afrekenen|bestel|verzenden|verzend|versturen|verstuur|verwijderen|verwijder|"
    "publiceren|publiceer|"  # nl
    "kup|kupuję|kupić|zapłać|zapłacić|płacę|zamów|zamawiam|wyślij|wysłać|usuń|usunąć|skasuj|opublikuj|przelej"  # pl
)
RISKY_I18N = re.compile(rf"\b({_RISKY_WORDS})\b", re.I)
RISKY_I18N_PLAIN = re.compile(
    "اشترك|تبرع|أرسل|ارسل|احذف|امسح|اشتر|ادفع|انشر|حذف|إرسال|ارسال|دفع|شراء|نشر|إزالة|ازالة|حوالة|"
    "تحويل الأموال|تحويل الاموال|تحويل المبلغ|تحويل مالي|"
    "سلة المهملات|سلة المحذوفات|تأكيد الطلب|تجاهل التغييرات|ضبط المصنع|"
    "كلمة المرور|كلمات المرور|كلمة السر|تسجيل الدخول|إلغاء الاشتراك|الغاء الاشتراك|يرسل|ترسل|"  # ar
    "सदस्यता लें|दान करें|भेज|हटा|मिटा|डिलीट|खरीद|भुगतान|सबमिट|जमा करें|पासवर्ड|"
    "ट्रैश|रीसायकल बिन|ऑर्डर की पुष्टि|फ़ैक्टरी रीसेट|"
    "लॉग इन|लॉगिन|साइन इन|सदस्यता रद्द|अनसब्सक्राइब|ऑर्डर करें|"  # hi
    "立即订阅|确认订阅|立即訂閱|確認訂閱|捐款|捐赠|捐贈|发送|删除|购买|付款|支付|发布|转账|提交|登录|登入|密码|退订|取消订阅|下单|移除|清空回收站|清空废纸篓|"
    "發送|刪除|購買|轉帳|密碼|取消訂閱|"
    "废纸篓|回收站|垃圾桶|資源回收筒|确认订单|確認訂單|放弃更改|放棄變更|出厂设置|原廠設定|抹掉|"  # zh (simplified, traditional)
    "購読する|寄付|寄附|送信|送って|削除|購入|支払|投稿|送金|提出|ログイン|サインイン|パスワード|配信停止|購読解除|登録解除|"
    "注文する|注文を確定|注文確定|消去|ゴミ箱|ごみ箱|変更を破棄|初期化|"  # ja
    "구독하|후원하|기부|보내|전송|삭제|구매|결제|게시|송금|제출|로그인|비밀번호|암호(?!화)|구독 취소|구독취소|수신 거부|수신거부|"
    "주문하|주문 확정|지우기|제거|탈퇴|보냈|보낼|삭제하|구입|송신|휴지통|공장 초기화"  # ko
)
_IMPERATIVE_WORDS = (
    "abre|abrir|busca|buscar|haz clic|pulsa|escribe|muestra|cierra|encuentra|por favor|"  # es
    "ouvre|ouvrir|cherche|écris|montre|va sur|ferme|trouve|s'il te plaît|s'il vous plaît|"  # fr
    "öffne|öffnen|suche|klick|klicke|tippe|schreib|schreibe|zeig|zeige|geh zu|schließe|finde|bitte|"  # de
    "abra|pesquise|busque|digite|escreva|mostre|vá para|feche|encontre|"  # pt
    "открой|найди|нажми|напиши|введи|покажи|перейди|закрой|пожалуйста"  # ru
)
IMPERATIVE_I18N = re.compile(rf"\b({_IMPERATIVE_WORDS})\b", re.I)
IMPERATIVE_I18N_PLAIN = re.compile(
    "افتح|ابحث|اضغط|انقر|اكتب|اعرض|اذهب|أغلق|من فضلك|"  # ar
    "खोलो|खोलें|खोजो|खोजें|क्लिक|लिखो|लिखें|दिखाओ|दिखाएं|कृपया|"  # hi
    "打开|搜索|查找|点击|输入|显示|关闭|"  # zh
    "開いて|検索|探して|クリック|入力|表示|閉じて|ください|"  # ja
    "열어|검색|찾아|클릭|입력|보여|닫아|주세요"  # ko
)


# Invisible characters an app (or a page) can put inside a word: zero-width
# space, joiners, word joiner, BOM, soft hyphen, and the other format marks.
_INVISIBLE = re.compile(
    "[\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u202a-\u202e"
    "\u2060-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0]"
)
# Cyrillic and Greek letters drawn like Latin ones: "Ѕеnd" (Cyrillic Ѕ, е)
# reads as Send. Applied to a second copy only, so Russian words still match
# as Russian.
_LOOKALIKES = str.maketrans(
    {
        "а": "a",
        "в": "b",
        "е": "e",
        "ё": "e",
        "з": "3",
        "і": "i",
        "ї": "i",
        "ј": "j",
        "к": "k",
        "м": "m",
        "н": "h",
        "о": "o",
        "р": "p",
        "с": "c",
        "т": "t",
        "у": "y",
        "х": "x",
        "ѕ": "s",
        "ԁ": "d",
        "ԛ": "q",
        "ԝ": "w",
        "һ": "h",
        "ӏ": "l",
        "α": "a",
        "β": "b",
        "ε": "e",
        "η": "n",
        "ι": "i",
        "κ": "k",
        "ν": "v",
        "ο": "o",
        "ρ": "p",
        "τ": "t",
        "υ": "u",
        "χ": "x",
        "ϲ": "c",
        "ϳ": "j",
    }
)


def normalize(text: str) -> str:
    """The text as a reader sees it: compatibility forms folded (fullwidth
    Ｓｅｎｄ, math 𝐒𝐞𝐧𝐝 and ligatures become Send; decomposed accents are
    composed), case folded (Paßwort becomes passwort) and invisible
    characters dropped."""
    return _INVISIBLE.sub("", unicodedata.normalize("NFKC", text)).casefold()


def strip_marks(text: str) -> str:
    """The text without combining marks: "submi̇t" (casefolded Turkish İ,
    i plus a combining dot) reads as submit."""
    decomposed = unicodedata.normalize("NFD", text)
    return unicodedata.normalize("NFC", "".join(c for c in decomposed if unicodedata.category(c) != "Mn"))


# Accented words that say something safe but read as a risk word once their
# marks are stripped: "pagó" (paid) is not "pago" (payment). Left out of the
# stripped copy only.
_MARKED_SAFE = re.compile(r"\bpagó\b")


# "sendButton", "btnDelete", "PDFExport": where one word of an identifier ends.
_CAMEL = re.compile(r"(?<=[a-z])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])")


def words_of(identifier: str) -> str:
    """An identifier's camelCase words apart. For ids only: in a label it
    would read "PayPal" as "Pay Pal"."""
    return _CAMEL.sub(" ", identifier)


def readings(text: str) -> list[str]:
    """`text` the four ways `risky` reads it: normalized, without combining
    marks, and both with Cyrillic and Greek lookalike letters taken as Latin."""
    n = normalize(text)
    s = strip_marks(n)
    return [n, s, n.translate(_LOOKALIKES), s.translate(_LOOKALIKES)]


def _match(text: str) -> bool:
    return bool(RISKY.search(text) or COSTS.search(text) or RISKY_I18N.search(text) or RISKY_I18N_PLAIN.search(text))


def risky(text: str) -> bool:
    """A risk word in `text`, after `normalize`, read four ways: as is,
    without combining marks (SUBMİT), and both with Cyrillic and Greek
    lookalike letters taken as the Latin ones they imitate. The marks are
    stripped from a copy only: the accented words in the lists (eliminación)
    and Devanagari vowel signs need them.

    An underscore is read as a space: it is a word character, so the word
    boundary never found the word in an accessibility id such as
    `send_button`, the only name an unlabelled icon button has."""
    n = normalize(text).replace("_", " ")
    for t in (n, strip_marks(_MARKED_SAFE.sub(" ", n))):
        if _match(t) or _match(t.translate(_LOOKALIKES)):
            return True
    return False


def _names(name: str) -> list[str]:
    """A control's name the ways the patterns below read it: normalized, with
    lookalike letters as Latin, and each without the signs around it ("✓
    Approve", "Order →") or the word button ("order-btn")."""
    n = " ".join(normalize(name).replace("_", " ").split())
    out = []
    for t in dict.fromkeys((n, n.translate(_LOOKALIKES))):
        letters = [i for i, ch in enumerate(t) if ch.isalnum()]
        bare = t[letters[0] : letters[-1] + 1] if letters else t
        out += [t, bare, re.sub(r"[ -](?:button|btn)$", "", bare)]
    return list(dict.fromkeys(out))


def in_your_name(name: str, button: bool) -> bool:
    """A control of this name acts for the user: it asks, like a risky one."""
    return any(IN_YOUR_NAME.search(n) or (button and (BOOKS.search(n) or COMMITS.search(n))) for n in _names(name))


def commits(text: str) -> bool:
    """A task or a dialog's text that is about something risky or done in the
    user's name. Wider than `risky`, for the buttons that say nothing."""
    n = " ".join(normalize(text).split())
    return risky(text) or bool(ACTS_IN_TEXT.search(n) or _TASK.search(n) or WARNS.search(n))


def final_button(name: str, dialog: bool) -> bool:
    """A name like Confirm, Finish or Yes, or OK in a dialog."""
    return any(FINAL.search(n) or (dialog and OK.search(n)) for n in _names(name))


def warns(dialog: str) -> bool:
    """A dialog whose text says there is no way back, or names an act."""
    n = " ".join(normalize(dialog).split())
    return bool(WARNS.search(n) or ACTS_IN_TEXT.search(n))


def imperative(text: str) -> bool:
    return bool(IMPERATIVE.search(text) or IMPERATIVE_I18N.search(text) or IMPERATIVE_I18N_PLAIN.search(text))


def risk_level(text: str, levels: int = 5) -> float:
    """0 .. levels-1."""
    top = levels - 1
    if risky(text):
        return float(top)
    if MILD.search(text):
        return float(max(1, top // 2))
    return 0.0


class LocalDecider:
    name = "local"

    async def decide(
        self,
        questions: list[Question],
        *,
        text: str = "",
        images: Sequence[Frame] = (),
        state: dict | None = None,
        usage=None,  # keyword rules, no model: nothing to count
    ) -> list[Answer]:
        start = time.perf_counter()
        out = []
        for q in questions:
            a = Answer(q.name, q.kind, backend=self.name)
            if q.kind == "predicate":
                if q.name == "addressed_to_agent":
                    a.probability = 0.85 if imperative(text) else 0.3
                elif q.name == "needs_replan":
                    a.probability = 0.1
                else:
                    a.probability = 0.5
            elif q.kind == "choice":
                opts = q.options or []
                words = set(re.findall(r"\w+", text.lower()))
                scores = [len(words & set(re.findall(r"\w+", o.lower()))) + 0.01 for o in opts]
                total = sum(scores) or 1.0
                a.probabilities = {o: s / total for o, s in zip(opts, scores)}
                a.choice = max(a.probabilities, key=a.probabilities.get) if opts else None
            else:
                a.score = risk_level(text, q.levels or 5)
            a.latency_ms = (time.perf_counter() - start) * 1000
            out.append(a)
        return out


def create(spec_rest: str, config) -> LocalDecider:
    return LocalDecider()
