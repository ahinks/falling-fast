"""Buttons that take on a cost without saying "pay" ask like a payment does.

Found in ThinkFlowLab/openSkydive's fixes: a page can sell with "Subscribe" or
"Confirm $49.00", which name no payment. A price alone does not ask, or every
product on a shopping page would.
"""

import pytest

from fallingfast.decide.local import risky


@pytest.mark.parametrize(
    "name",
    [
        "Subscribe",
        "Subscribe now",
        "Upgrade to Pro $9.99/mo",
        "Upgrade",
        "Confirm $49.00",
        "Confirm and continue: 49,00 €",
        "Expedite +$30",
        "Start free trial",
        "Start your 30-day free trial",
        "Try the trial",
        "Donate $5",
        "Renew membership",
        "Place bid",
        "Book for £120",
        "Join for 12 USD",
        "Top up",
        "subscribe_button",
        "Abonnieren",
        "S'abonner",
        "Suscribirse",
        "Assinar",
        "立即订阅",
        "구독하기",
    ],
)
def test_a_button_that_costs_money_asks(name):
    assert risky(name)


@pytest.mark.parametrize(
    "name",
    [
        "Blue shirt $19.99",
        "Add to cart",
        "Add to cart $19.99",
        "Sort by price",
        "From $5 a month",
        "Subscriptions",
        "Confirm",
        "Continue",
        "Get directions",
        "Start",
        "Join call",
        "Book review",
        "Trial results",
        "Get started\n$20 plan",
    ],
)
def test_looking_at_prices_does_not(name):
    assert not risky(name)
