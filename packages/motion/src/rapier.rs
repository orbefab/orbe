//! The same model on Rapier 0.36, in its reduced-coordinate form, which is the closer of its
//! two to a build with heavy arms on light motors. Rapier's joints run along X, so each frame
//! is turned to bring our Z there.

use rapier3d_f64::na;
use rapier3d_f64::prelude::*;

use crate::math::{M3, V3, add, transpose, turn, z_axis};
use crate::{Contact, GRAVITY, Joint, Model, Push, Solver};

pub struct Rapier {
    model: Model,
    world: PhysicsWorld,
    bodies: Vec<RigidBodyHandle>,
    joints: Vec<Option<MultibodyJointHandle>>,
}

/// Rows of the turn that takes X to Z, Y to X and Z to Y.
const X_TO_Z: M3 = [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]];

fn vec(v: V3) -> Vector {
    Vector::new(v[0], v[1], v[2])
}

fn pose(at: V3, m: &M3) -> Pose {
    let columns = transpose(m).map(vec);
    let matrix = Matrix::from_cols(columns[0], columns[1], columns[2]);
    Pose::from_parts(vec(at), Rotation::from_mat3(&matrix))
}

impl Rapier {
    pub fn new(model: &Model) -> Rapier {
        let mut world = PhysicsWorld {
            gravity: Vector::new(0.0, 0.0, -GRAVITY),
            ..PhysicsWorld::default()
        };
        // Its tolerances scale with the size of what it moves: centimetres here.
        world.integration_parameters.length_unit = 0.01;
        world.integration_parameters.friction_model = FrictionModel::Coulomb;
        let fixed = world.insert_body(RigidBodyBuilder::fixed());
        for plane in &model.ground {
            let ground = ColliderBuilder::halfspace(na::Unit::new_unchecked(vec(plane.normal)))
                .translation(vec(plane.normal) * plane.offset)
                .friction(plane.friction)
                .friction_combine_rule(CoefficientCombineRule::Min)
                .collision_groups(groups(Group::GROUP_1, Group::GROUP_2));
            world.insert_collider(ground, Some(fixed));
        }
        let mut frames: Vec<(V3, M3)> = Vec::new();
        let (mut bodies, mut joints) = (Vec::new(), Vec::new());
        for body in &model.bodies {
            let (at, facing) = match body.parent {
                Some(p) => {
                    let (at, facing) = &frames[p];
                    let there = add(*at, turn(facing, body.at));
                    (there, crate::math::compose(facing, &body.turn))
                }
                None => (body.at, body.turn),
            };
            let columns = transpose(&body.inertia).map(vec);
            let inertia = Matrix::from_cols(columns[0], columns[1], columns[2]);
            let mass = MassProperties::with_inertia_matrix(vec(body.com), body.mass, inertia);
            let handle = world.insert_body(
                RigidBodyBuilder::dynamic()
                    .pose(pose(at, &facing))
                    .additional_mass_properties(mass)
                    .can_sleep(false),
            );
            for contact in &body.contacts {
                let shape = match contact {
                    Contact::Point(p) => ColliderBuilder::ball(5e-4).translation(vec(*p)),
                    // Rapier's cylinder stands along Y.
                    Contact::Rim { at, radius } => ColliderBuilder::cylinder(1e-3, *radius)
                        .position(pose(
                            *at,
                            &[[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
                        )),
                };
                let shape = (shape.density(0.0).friction(1e3))
                    .friction_combine_rule(CoefficientCombineRule::Min)
                    .collision_groups(groups(Group::GROUP_2, Group::GROUP_1));
                world.insert_collider(shape, Some(handle));
            }
            let free = match body.joint {
                Joint::Turn { .. } => Some((JointAxesMask::LOCKED_REVOLUTE_AXES, JointAxis::AngX)),
                Joint::Slide { .. } => {
                    Some((JointAxesMask::LOCKED_PRISMATIC_AXES, JointAxis::LinX))
                }
                Joint::Loose => None,
            };
            joints.push(free.and_then(|(locked, axis)| {
                let mut joint = GenericJointBuilder::new(locked)
                    .local_frame1(pose(body.at, &crate::math::compose(&body.turn, &X_TO_Z)))
                    .local_frame2(pose([0.0; 3], &X_TO_Z));
                if let Some(range) = body.joint.range() {
                    joint = joint.limits(axis, range);
                }
                let parent = body.parent.map_or(fixed, |p| bodies[p]);
                let made = world.insert_multibody_joint(parent, handle, joint);
                let (multibody, _) = world.multibody_joints.get_mut(made?)?;
                multibody.damping_mut().fill(0.0);
                made
            }));
            bodies.push(handle);
            frames.push((at, facing));
        }
        for pin in &model.pins {
            let of = |body: Option<usize>| body.map_or(fixed, |i| bodies[i]);
            let joint = SphericalJointBuilder::new()
                .local_anchor1(vec(pin.at_a))
                .local_anchor2(vec(pin.at_b));
            world.insert_impulse_joint(of(pin.a), of(pin.b), joint);
        }
        Rapier {
            model: model.clone(),
            world,
            bodies,
            joints,
        }
    }
}

fn groups(own: Group, other: Group) -> InteractionGroups {
    InteractionGroups::new(own, other, InteractionTestMode::And)
}

impl Solver for Rapier {
    fn step(&mut self, dt: f64, push: &[Push]) {
        self.world.integration_parameters.dt = dt;
        for &body in &self.bodies {
            self.world.bodies[body].reset_forces(true);
            self.world.bodies[body].reset_torques(true);
        }
        for (i, body) in self.model.bodies.iter().enumerate() {
            let Some(joint) = self.joints[i] else {
                continue;
            };
            let friction = body.joint.friction() + push[i].friction;
            let along = z_axis(&self.pose(i).1);
            let (multibody, link) = (self.world.multibody_joints.get_mut(joint)).expect("a joint");
            let turns = matches!(body.joint, Joint::Turn { .. });
            let axis = if turns {
                JointAxis::AngX
            } else {
                JointAxis::LinX
            };
            let freedom = {
                let link = multibody.link_mut(link).expect("a link");
                if friction > 0.0 {
                    link.joint.data.set_motor_velocity(axis, 0.0, 1e3);
                    link.joint
                        .data
                        .set_motor_model(axis, MotorModel::ForceBased);
                    link.joint.data.set_motor_max_force(axis, friction);
                }
                link.assembly_id()
            };
            multibody.damping_mut()[freedom] = push[i].damping;
            multibody.armature_mut()[freedom] = push[i].inertia;
            if push[i].torque != 0.0 {
                let torque = vec(along) * push[i].torque;
                self.world.bodies[self.bodies[i]].add_torque(torque, true);
                if let Some(p) = body.parent {
                    self.world.bodies[self.bodies[p]].add_torque(-torque, true);
                }
            }
        }
        self.world.step();
    }

    fn joint(&self, body: usize) -> [f64; 2] {
        let Some(joint) = self.joints[body] else {
            let body = &self.world.bodies[self.bodies[body]];
            return [body.translation().z, body.linvel().x];
        };
        let (multibody, link) = self.world.multibody_joints.get(joint).expect("a joint");
        let link = multibody.link(link).expect("a link");
        let first = usize::from(matches!(self.model.bodies[body].joint, Joint::Turn { .. })) * 3;
        [
            link.joint.coords()[first],
            multibody.joint_velocity(link)[0],
        ]
    }

    fn pose(&self, body: usize) -> (V3, M3) {
        let at = self.world.bodies[self.bodies[body]].position();
        let m = Matrix::from_quat(at.rotation);
        let columns = [m.x_axis, m.y_axis, m.z_axis].map(|c| [c.x, c.y, c.z]);
        (at.translation.into(), transpose(&columns))
    }
}
