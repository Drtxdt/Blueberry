"""Program identities shared by the ConPTY collector and the offline audits."""

import re

PSC_806 = {
    "PSCompletions.ps1": "810C0434393A44D225F02AB2A2906F5E276ED983743DCA4BC2111E3A2971BE4C",
    "bin/windows-x64/psc.exe": "51174F80E0D609C902BB0CF2BEB7308596AFBC78ABA58486C0D58749060CAD48",
    "bin/windows-x64/psc-menu.exe": "172402284F368C882FDD9BF70E43BD8BFFF5541CCC4A1BFFF988EA9563C786FD",
}


def check_hashes(engine, hashes):
    if engine == "psc":
        if hashes != PSC_806:
            raise ValueError("Expected the pinned PSCompletions 8.0.6 distribution")
    elif (
        engine != "next"
        or not isinstance(hashes, dict)
        or set(hashes) != {"exe"}
        or not isinstance(hashes["exe"], str)
        or not re.fullmatch("[0-9A-F]{64}", hashes["exe"])
    ):
        raise ValueError("Expected a Blueberry Next executable SHA-256")
