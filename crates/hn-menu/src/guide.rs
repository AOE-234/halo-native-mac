//! One sentence on how to win, and tips for a few missions. Ported from Halo Couch's `lobby/src/guide.rs`.
use crate::{MatchPlan, Room};

pub trait Objective {
    fn objective(&self) -> &'static str;
}

impl Objective for MatchPlan {
    fn objective(&self) -> &'static str {
        match self.mode().id.as_str() {
            "slayer" if self.rule().team => {
                "Work together. Your team gets a point for each opponent you take out."
            }
            "slayer" => {
                "Everyone plays for themselves. Score a point each time you take out another player."
            }
            "ctf" => "Bring the other team’s flag back to your base. Protect your own flag, too.",
            "koth" => "Stand inside the marked area to score. Watch for it to move.",
            "oddball" => "Pick up the skull. The longer you hold it, the more you score.",
            "assault" => {
                "Take the marked objective to the other team’s base. Follow the prompt there."
            }
            "juggernaut" => "Find the marked player. Take their place and stay in the lead.",
            "race" | "rocket-race" => {
                "Follow the markers and reach the checkpoints before the other players."
            }
            "territories" => "Find the marked areas and stay inside them to take control.",
            "infection" | "flood" => {
                "Survivors try to stay alive. Infected players try to turn everyone else."
            }
            "escalation" => "Earn points to move through each stage. Finish the last stage first.",
            "grifball" => "Carry the ball across the court and score in the other team’s goal.",
            "ricochet" => "Throw or carry the ball into the opposing team’s goal.",
            "forge" => {
                "Build together. Press up on the direction pad to enter the editor. Open the menu to save a copy."
            }
            "vip" => "Protect your marked teammate and find the other team’s VIP.",
            "action-sack" => "Look for the marked targets. Each mini-game has its own rules.",
            "firefight" => {
                "Stay alive through each wave. Check the score and watch for the next round."
            }
            "extraction" => {
                "Reach a marked site, start the extraction and defend it until it finishes."
            }
            "dominion" => "Capture the bases and hold them to earn points for your team.",
            "regicide" => "The leader wears the crown. Catch the leader for bonus points.",
            "invasion" => {
                "One team attacks the marked areas and the other defends. Watch the timer."
            }
            "stockpile" => {
                "Collect flags and keep them in your team’s zone until the countdown ends."
            }
            "headhunter" => "Collect the dropped skulls and take them to a marked scoring zone.",
            "halo-ball" => "Move the balls into the other team’s goal to score.",
            "spartan-ops" => {
                "Play this chapter together. Follow the markers and help each other finish each task."
            }
            "campaign" => {
                "You’re on the same team. Stay together and follow the mission. Choose the next mission in the lobby."
            }
            _ => "Follow the markers on your part of the screen.",
        }
    }
}

impl Room {
    pub fn waiting_for_spawn(&self) -> bool {
        self.plan.mode().id == "campaign"
            && matches!(self.plan.game().id.as_str(), "halo1" | "halo2")
            && self.party.seats.len() >= 3
    }
    pub fn mission_tip(&self) -> Option<&'static str> {
        if self.film || self.plan.mode().id != "campaign" || self.party.seats.len() < 2 {
            return None;
        }
        match (self.plan.game().id.as_str(), self.plan.level().id) {
            ("halo1", 0) => Some(
                "Player 1, tap the top button on the right to skip the movie and start together.",
            ),
            ("halo2", 31) if self.waiting_for_spawn() => Some(
                "Player 1, tap the bottom button to skip the movie. Players 1 and 2, walk ahead.",
            ),
            ("halo2", 31) => {
                Some("Player 1, push forward and tap the bottom button to skip the movie.")
            }
            ("halo4", 104) => {
                Some("Player 1, hold the bottom button, then the top button to skip the movie.")
            }
            _ if self.waiting_for_spawn() => {
                Some("Players 1 and 2, walk away from where you start to make room for the others.")
            }
            _ => None,
        }
    }
}
