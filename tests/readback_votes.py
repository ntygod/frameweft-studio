"""Replay the Munich and Greenfield OCR votes without codecs or a language pack."""
from edit_controls import judge, readback_alarms


def row(frame, *candidates, clipped=False):
    return dict(frame=frame, geometry='tracked', status='review',
                candidates=candidates, clipped=clipped)


def test_readback():
    # In the filmed number, the recognizer confused the leading minus
    # with a dot. The old suffix check certified all three wrong frames.
    result = judge('802', '1602', [
        row(112, ('·802', 3), ('一 802」', 1)),
        row(150, ('9802', 3), ('9802；', 2), ('9802j', 1)),
        row(167, ('·802', 3), ('一 802', 2)),
    ])
    assert result['states']['suspect'] == [112, 167]
    assert result['states']['contradicted'] == [150]
    assert not result['states']['confirmed'] and readback_alarms(result)

    # Strong votes for a clipped line are still only partial evidence.
    result = judge('格林菲尔德', 'GREENFIELD', [
        row(1280, ('格林菲尔德', 9)),
        row(1320, ('格林菲尔德', 4), clipped=True),
    ])
    assert result['states']['confirmed'] == [1280]
    assert result['verdict'] == 'partial'


if __name__ == '__main__':
    test_readback()
